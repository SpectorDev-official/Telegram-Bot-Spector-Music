use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::time::Duration;

use ferogram::{ForwardOptions, InputMessage, tl};
use tokio::process::Command;
use tracing::warn;

use crate::bot_api::ReplyTarget;
use crate::cinema;
use crate::db::MediaCacheEntry;
use crate::emoji::{self, tag};
use crate::format::{escape_html, format_hhmmss, friendly_error};
use crate::markups::Btn;
use crate::media;
use crate::state::{AppState, now_unix_f64};
use crate::telegram_helpers::{delete_chat_messages, load_thumb_bytes, safe_reply_rich};

/// Removes temporary downloaded/converted media files cleanly on scope exit.
pub struct TempFilesCleanup(pub Vec<PathBuf>);

impl TempFilesCleanup {
    pub fn push(&mut self, path: PathBuf) {
        self.0.push(path);
    }
}

impl Drop for TempFilesCleanup {
    fn drop(&mut self) {
        for p in &self.0 {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// Remuxes MKV/WebM/non-MP4 containers to faststart MP4 so Telegram streams natively inline.
pub async fn remux_to_mp4_if_needed(raw_path: PathBuf) -> (PathBuf, bool) {
    let is_mp4 = raw_path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("mp4"));
    if is_mp4 {
        return (raw_path, false);
    }
    let out_path = raw_path.with_extension("mp4");
    for extra_args in [
        &[
            "-map",
            "0:v:0",
            "-map",
            "0:a?",
            "-map",
            "0:s?",
            "-c:v",
            "copy",
            "-c:a",
            "copy",
            "-c:s",
            "mov_text",
            "-movflags",
            "+faststart",
        ][..],
        &[
            "-map",
            "0:v:0",
            "-map",
            "0:a?",
            "-sn",
            "-c:v",
            "copy",
            "-c:a",
            "copy",
            "-movflags",
            "+faststart",
        ][..],
    ] {
        let status = tokio::time::timeout(
            Duration::from_secs(180),
            Command::new("ffmpeg")
                .args(["-v", "error", "-y", "-i"])
                .arg(&raw_path)
                .args(extra_args)
                .arg(&out_path)
                .status(),
        )
        .await;
        if matches!(status, Ok(Ok(s)) if s.success())
            && tokio::fs::metadata(&out_path)
                .await
                .is_ok_and(|m| m.len() > 64 * 1024 && m.len() <= cinema::TELEGRAM_MAX_UPLOAD_BYTES)
        {
            let _ = tokio::fs::remove_file(&raw_path).await;
            return (out_path, true);
        }
        let _ = tokio::fs::remove_file(&out_path).await;
    }
    (raw_path, false)
}

/// Ensures downloaded audio is `.mp3` or `.m4a` so Telegram renders a rich Music player
/// card (with title, performer, duration, and album cover) instead of an OGG Voice Note.
pub async fn ensure_uploadable_audio_path(raw_path: PathBuf) -> (PathBuf, bool) {
    let ext = raw_path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if matches!(ext.as_str(), "mp3" | "m4a") {
        return (raw_path, false);
    }

    // `.webm` / `.opus` / `.ogg` cannot safely stream-copy into Telegram Music without voice flags;
    // convert cleanly to ID3-tagged MP3 so all clients render full album art + track controls.
    if !matches!(ext.as_str(), "webm" | "opus" | "ogg" | "oga") {
        let m4a_path = raw_path.with_extension("m4a");
        let status = tokio::time::timeout(
            Duration::from_secs(120),
            Command::new("ffmpeg")
                .args(["-v", "error", "-y", "-i"])
                .arg(&raw_path)
                .args(["-vn", "-c:a", "copy", "-movflags", "+faststart"])
                .arg(&m4a_path)
                .status(),
        )
        .await;
        if matches!(status, Ok(Ok(s)) if s.success())
            && tokio::fs::metadata(&m4a_path)
                .await
                .is_ok_and(|m| m.len() > 8 * 1024 && m.len() <= cinema::TELEGRAM_MAX_UPLOAD_BYTES)
        {
            let _ = tokio::fs::remove_file(&raw_path).await;
            return (m4a_path, true);
        }
        let _ = tokio::fs::remove_file(&m4a_path).await;
    }

    let mp3_path = raw_path.with_extension("mp3");
    let status = tokio::time::timeout(
        Duration::from_secs(180),
        Command::new("ffmpeg")
            .args(["-v", "error", "-y", "-i"])
            .arg(&raw_path)
            .args(["-vn", "-c:a", "libmp3lame", "-b:a", "192k", "-id3v2_version", "3"])
            .arg(&mp3_path)
            .status(),
    )
    .await;
    if matches!(status, Ok(Ok(s)) if s.success())
        && tokio::fs::metadata(&mp3_path)
            .await
            .is_ok_and(|m| m.len() > 8 * 1024 && m.len() <= cinema::TELEGRAM_MAX_UPLOAD_BYTES)
    {
        let _ = tokio::fs::remove_file(&raw_path).await;
        return (mp3_path, true);
    }
    let _ = tokio::fs::remove_file(&mp3_path).await;
    (raw_path, false)
}

/// Probes `(width, height, duration_secs)` of a video file via `ffprobe`.
pub async fn probe_video_geometry(path: &Path) -> (i32, i32, i64) {
    let out = tokio::time::timeout(
        Duration::from_secs(15),
        Command::new("ffprobe")
            .args([
                "-v",
                "error",
                "-select_streams",
                "v:0",
                "-show_entries",
                "stream=width,height:format=duration",
                "-of",
                "default=noprint_wrappers=1",
            ])
            .arg(path)
            .output(),
    )
    .await;
    let Ok(Ok(output)) = out else {
        return (1280, 720, 0);
    };
    let text = String::from_utf8_lossy(&output.stdout);
    let mut w = 1280;
    let mut h = 720;
    let mut dur = 0;
    for line in text.lines() {
        if let Some((k, v)) = line.split_once('=') {
            match k.trim() {
                "width" => {
                    if let Ok(parsed) = v.trim().parse::<i32>()
                        && parsed > 0
                    {
                        w = parsed;
                    }
                }
                "height" => {
                    if let Ok(parsed) = v.trim().parse::<i32>()
                        && parsed > 0
                    {
                        h = parsed;
                    }
                }
                "duration" => {
                    if let Ok(parsed) = v.trim().parse::<f64>()
                        && parsed.is_finite()
                        && parsed > 0.0
                    {
                        dur = parsed.round() as i64;
                    }
                }
                _ => {}
            }
        }
    }
    (w, h, dur)
}

/// Copies an archived Telegram message without forward attribution (`drop_author: true`).
pub async fn copy_cached_telegram_message(
    state: &AppState,
    dest_chat_id: i64,
    source_chat_id: i64,
    source_msg_id: i32,
) -> Result<(), String> {
    let opts = ForwardOptions {
        drop_author: true,
        ..Default::default()
    };
    let msgs = state
        .bot
        .forward_messages(dest_chat_id, &[source_msg_id], source_chat_id, opts)
        .await
        .map_err(|e| e.to_string())?;
    if msgs.is_empty() {
        return Err(String::from("cached source message not accessible"));
    }
    Ok(())
}

/// Uploads an optional thumbnail image and returns `UploadedFile` for attachment builders.
pub async fn upload_optional_thumb(
    state: &AppState,
    thumb_url: Option<&str>,
    thumb_path: &Path,
) -> Option<ferogram::UploadedFile> {
    let bytes = load_thumb_bytes(state, thumb_url).await?;
    if tokio::fs::write(thumb_path, &bytes).await.is_err() {
        return None;
    }
    state.bot.upload_file(thumb_path).await.ok()
}

/// Sends prepared `InputMedia` either to the active archive channel (if configured and writable)
/// or directly into `dest_chat_id`, returning `(source_chat_id, sent_msg, sent_directly)`.
pub async fn send_media_to_archive_or_direct(
    state: &AppState,
    dest_chat_id: i64,
    media: tl::enums::InputMedia,
    input: &InputMessage,
) -> Result<(i64, ferogram::update::IncomingMessage, bool), String> {
    let archive_chat = state.effective_cache_chat_id().await;
    if archive_chat != 0 && archive_chat != dest_chat_id {
        match state.bot.send_file(archive_chat, media.clone(), input).await {
            Ok(sent) => return Ok((archive_chat, sent, false)),
            Err(err) => {
                warn!(
                    archive_chat,
                    dest_chat_id,
                    error = %err,
                    "Archive channel upload failed; falling back to direct chat delivery"
                );
            }
        }
    }
    let sent = state
        .bot
        .send_file(dest_chat_id, media, input)
        .await
        .map_err(|e| format!("خطا در ارسال فایل در تلگرام: {e}"))?;
    Ok((dest_chat_id, sent, true))
}

fn fnv1a_128_hex(input: &str) -> String {
    let mut h1: u64 = 0xcbf2_9ce4_8422_2325;
    let mut h2: u64 = 0x8422_2325_cbf2_9ce4;
    for &b in input.as_bytes() {
        h1 ^= u64::from(b);
        h1 = h1.wrapping_mul(0x0100_0000_01b3);
        h2 ^= u64::from(b ^ 0x5a);
        h2 = h2.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h1:016x}{h2:016x}")
}

/// Extracts canonical 11-character YouTube video ID from standard watch, short, shorts, music, or live URLs.
pub fn extract_youtube_video_id(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.len() == 11
        && trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Some(trimmed.to_string());
    }
    if let Some(idx) = trimmed.find("v=") {
        let rest = &trimmed[idx + 2..];
        let id: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .collect();
        if id.len() == 11 {
            return Some(id);
        }
    }
    for marker in ["youtu.be/", "/shorts/", "/live/", "/embed/"] {
        if let Some(idx) = trimmed.find(marker) {
            let rest = &trimmed[idx + marker.len()..];
            let id: String = rest
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
                .collect();
            if id.len() == 11 {
                return Some(id);
            }
        }
    }
    None
}

/// Produces a stable, collision-resistant cache key for YouTube, Melody, Quick Music, and Direct URLs.
pub fn normalize_media_cache_key(source: &str, raw_id_or_url: &str, is_video: bool) -> String {
    let kind = if is_video { "v" } else { "a" };
    let norm = raw_id_or_url.trim();
    if source == "yt"
        && let Some(yt_id) = extract_youtube_video_id(norm)
    {
        return format!("yt:{kind}:{yt_id}");
    }
    if source == "mz" {
        let slug = norm
            .trim_start_matches("mz:")
            .trim_end_matches('/')
            .to_ascii_lowercase();
        if slug.len() <= 48
            && slug
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        {
            return format!("mz:{kind}:{slug}");
        }
    }
    format!("{source}:{kind}:{}", fnv1a_128_hex(norm))
}

#[derive(Debug, Clone)]
pub struct TelegramMediaDeliveryReq {
    pub cache_key: String,
    pub source: &'static str,
    pub title: String,
    pub performer: String,
    pub source_url: String,
    pub direct_download_url: Option<String>,
    pub thumb_url: Option<String>,
    pub duration_hint: i64,
    pub is_video: bool,
    pub status_heading: String,
    pub footer_label: String,
}

/// Checks whether a cached Telegram entry already exists for the given key.
pub async fn has_cached_media_entry(state: &AppState, cache_key: &str) -> bool {
    matches!(state.db.get_media_cache(cache_key).await, Ok(Some(_)))
}

/// Unified pipeline for delivering YouTube, SoundCloud/Melody, Quick Music, and Direct links
/// directly inside Telegram (PV & Groups) with archive channel caching (`drop_author: true`),
/// singleflight stampede deduplication, rich custom-emoji captions, and proper album/video thumbnails.
pub async fn deliver_external_media_to_telegram(
    state: &Arc<AppState>,
    chat_id: i64,
    reply: ReplyTarget,
    req: TelegramMediaDeliveryReq,
    fallback_rows: Option<&[Vec<Btn>]>,
) {
    // 1) Fast path: copy already-archived Telegram message in <1s with zero bandwidth or CPU.
    if let Ok(Some(cached)) = state.db.get_media_cache(&req.cache_key).await {
        if copy_cached_telegram_message(
            state,
            chat_id,
            cached.source_chat_id,
            cached.source_msg_id,
        )
        .await
        .is_ok()
        {
            return;
        }
        let _ = state.db.delete_media_cache(&req.cache_key).await;
    }

    let status_html = format!(
        "<h4>{} {}</h4><p><b>{}</b><br/>در صورت وجود در آرشیو فوری ارسال می‌شود، در غیر این صورت دریافت و با پوشش کامل در تلگرام آپلود خواهد شد.</p>",
        tag(emoji::OUTBOX),
        escape_html(&req.status_heading),
        escape_html(&req.title),
    );
    let Some(status_msg_id) = safe_reply_rich(state, chat_id, reply, status_html, None).await
    else {
        return;
    };

    // Quick HEAD check for direct URLs exceeding Telegram's upload cap before consuming disk.
    if let Some(ref direct_url) = req.direct_download_url
        && let Some(len) = cinema::probe_remote_content_length(&state.http, direct_url).await
        && len > cinema::TELEGRAM_MAX_UPLOAD_BYTES
    {
        delete_chat_messages(&state.bot, chat_id, &[status_msg_id]).await;
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!(
                "<h4>{} حجم فایل بیشتر از سقف تلگرام است</h4><p>حجم <b>{}</b> بالای <b>۱۹۵۰ مگابایت</b> است و امکان ارسال مستقیم به عنوان فایل تلگرام وجود ندارد.</p>",
                tag(emoji::WARN),
                escape_html(&req.title),
            ),
            fallback_rows,
        )
        .await;
        return;
    }

    let delivered_direct = Arc::new(AtomicBool::new(false));
    let delivered_flag = delivered_direct.clone();
    let st = state.clone();
    let ck = req.cache_key.clone();
    let req_clone = req.clone();

    let res = state
        .coalesce_media_cache(&req.cache_key, || async move {
            let _job_permit = st
                .media_job_semaphore
                .clone()
                .acquire_owned()
                .await
                .map_err(|_| String::from("صف پردازش دانلود در این لحظه بسته شده است."))?;

            if let Ok(Some(hit)) = st.db.get_media_cache(&ck).await {
                return Ok(hit);
            }

            let _ = tokio::fs::create_dir_all(&st.config.downloads_dir).await;
            if let Some(avail) = cinema::available_disk_bytes(&st.config.downloads_dir).await
                && avail < cinema::MIN_DISK_HEADROOM_BYTES
            {
                return Err(String::from(
                    "فضای دیسک موقت سرور برای آپلود کافی نیست؛ لطفاً دقایقی دیگر تلاش کنید.",
                ));
            }

            let uid_part = &uuid::Uuid::new_v4().simple().to_string()[..10];
            let out_base = st
                .config
                .downloads_dir
                .join(format!("tgmedia_{}_{}", req_clone.source, uid_part));
            let thumb_path = st
                .config
                .downloads_dir
                .join(format!("tgmedia_th_{}.jpg", uid_part));
            let mut cleanup = TempFilesCleanup(vec![thumb_path.clone()]);

            let (downloaded_path, probed_title, dl_dur) =
                if let Some(ref direct_url) = req_clone.direct_download_url {
                    let ext_guess = if req_clone.is_video { "mp4" } else { "mp3" };
                    let direct_tmp = out_base.with_extension(ext_guess);
                    cleanup.push(direct_tmp.clone());
                    match cinema::download_url_to_file_bounded(
                        &st.http,
                        direct_url,
                        &direct_tmp,
                        cinema::TELEGRAM_MAX_UPLOAD_BYTES,
                    )
                    .await
                    {
                        Ok(_) => (direct_tmp, req_clone.title.clone(), req_clone.duration_hint),
                        Err(_) => {
                            let dl = media::ytdlp_download(
                                &req_clone.source_url,
                                &out_base,
                                req_clone.is_video,
                            )
                            .await
                            .map_err(|e| e.to_string())?;
                            cleanup.push(dl.file_path.clone());
                            (dl.file_path, dl.title, dl.duration)
                        }
                    }
                } else {
                    let dl = media::ytdlp_download(
                        &req_clone.source_url,
                        &out_base,
                        req_clone.is_video,
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                    cleanup.push(dl.file_path.clone());
                    (dl.file_path, dl.title, dl.duration)
                };

            let (final_path, width, height, dur_secs) = if req_clone.is_video {
                cleanup.push(downloaded_path.with_extension("mp4"));
                let (fp, _) = remux_to_mp4_if_needed(downloaded_path).await;
                cleanup.push(fp.clone());
                let (w, h, pd) = probe_video_geometry(&fp).await;
                let dur = if pd > 0 {
                    pd
                } else if dl_dur > 0 {
                    dl_dur
                } else {
                    req_clone.duration_hint
                };
                (fp, w, h, dur)
            } else {
                cleanup.push(downloaded_path.with_extension("m4a"));
                cleanup.push(downloaded_path.with_extension("mp3"));
                let (fp, _) = ensure_uploadable_audio_path(downloaded_path).await;
                cleanup.push(fp.clone());
                let pd = media::get_media_duration(&fp).await.round() as i64;
                let dur = if pd > 0 {
                    pd
                } else if dl_dur > 0 {
                    dl_dur
                } else {
                    req_clone.duration_hint
                };
                (fp, 0, 0, dur)
            };

            let final_size = tokio::fs::metadata(&final_path)
                .await
                .map(|m| m.len())
                .unwrap_or(0);
            if final_size == 0 {
                return Err(String::from("فایل دانلود شده خالی یا خراب بود."));
            }
            if final_size > cinema::TELEGRAM_MAX_UPLOAD_BYTES {
                return Err(String::from(
                    "حجم فایل نهایی بالاتر از سقف مجاز ۱۹۵۰ مگابایت تلگرام است.",
                ));
            }

            let thumb_uploaded =
                upload_optional_thumb(&st, req_clone.thumb_url.as_deref(), &thumb_path).await;

            let title_final = if !req_clone.title.trim().is_empty()
                && req_clone.title != "فایل رسانه"
            {
                req_clone.title.clone()
            } else if !probed_title.trim().is_empty() {
                probed_title
            } else {
                req_clone.title.clone()
            };
            let performer_final = if !req_clone.performer.trim().is_empty() {
                req_clone.performer.clone()
            } else {
                String::from("Spector Media")
            };

            let mut uploaded = st
                .bot
                .upload_file(&final_path)
                .await
                .map_err(|e| format!("خطا در آپلود به تلگرام: {e}"))?
                .duration(dur_secs.max(0) as f64);

            if req_clone.is_video {
                uploaded = uploaded.dimensions(width, height);
            } else {
                uploaded = uploaded
                    .title(title_final.clone())
                    .performer(performer_final.clone());
            }
            let media_payload = uploaded.as_auto_media_with_thumbnail(thumb_uploaded.as_ref());

            let dur_str = if dur_secs > 0 {
                format_hhmmss(dur_secs)
            } else {
                String::from("نامشخص")
            };
            let head_icon = if req_clone.is_video {
                emoji::VIDEO
            } else {
                emoji::MUSIC
            };
            let caption = if req_clone.is_video {
                format!(
                    "{} <b>{}</b>\n{} زمان: <code>{}</code> • {} <i>{}</i>",
                    tag(head_icon),
                    escape_html(&title_final),
                    tag(emoji::CLOCK),
                    dur_str,
                    tag(emoji::CLOUD),
                    escape_html(&req_clone.footer_label),
                )
            } else {
                format!(
                    "{} <b>{}</b>\n{} هنرمند: <code>{}</code> • {} <code>{}</code>\n{} <i>{}</i>",
                    tag(head_icon),
                    escape_html(&title_final),
                    tag(emoji::USER),
                    escape_html(&performer_final),
                    tag(emoji::CLOCK),
                    dur_str,
                    tag(emoji::CLOUD),
                    escape_html(&req_clone.footer_label),
                )
            };
            let input = InputMessage::html(caption);
            let (source_chat_id, sent, sent_directly) =
                send_media_to_archive_or_direct(&st, chat_id, media_payload, &input).await?;
            if sent_directly {
                delivered_flag.store(true, AtomicOrdering::Release);
            }

            let doc = sent.document();
            let entry = MediaCacheEntry {
                key: ck.clone(),
                source: req_clone.source.to_string(),
                is_video: req_clone.is_video,
                source_chat_id,
                source_msg_id: sent.id(),
                doc_id: doc.as_ref().map(|d| d.id()).unwrap_or(0),
                access_hash: doc.as_ref().map(|d| d.access_hash()).unwrap_or(0),
                file_size: final_size as i64,
                duration_secs: dur_secs,
                width,
                height,
                title: title_final,
                performer: performer_final,
                thumb_url: req_clone.thumb_url,
                created_unix: now_unix_f64() as i64,
            };
            let _ = st.db.upsert_media_cache(&entry).await;
            Ok(entry)
        })
        .await;

    match res {
        Ok(entry) => {
            if !delivered_direct.load(AtomicOrdering::Acquire)
                && let Err(e) = copy_cached_telegram_message(
                    state,
                    chat_id,
                    entry.source_chat_id,
                    entry.source_msg_id,
                )
                .await
            {
                let _ = state.db.delete_media_cache(&req.cache_key).await;
                delete_chat_messages(&state.bot, chat_id, &[status_msg_id]).await;
                safe_reply_rich(
                    state,
                    chat_id,
                    reply,
                    friendly_error(&e, "ارسال فایل در تلگرام"),
                    fallback_rows,
                )
                .await;
                return;
            }
            delete_chat_messages(&state.bot, chat_id, &[status_msg_id]).await;
        }
        Err(e) => {
            delete_chat_messages(&state.bot, chat_id, &[status_msg_id]).await;
            safe_reply_rich(
                state,
                chat_id,
                reply,
                format!(
                    "<h4>{} ارسال فایل ناموفق بود</h4><p>{}</p>",
                    tag(emoji::WARN),
                    escape_html(&e),
                ),
                fallback_rows,
            )
            .await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_youtube_id_from_all_common_url_shapes() {
        for sample in [
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ",
            "https://youtu.be/dQw4w9WgXcQ?t=12",
            "https://music.youtube.com/watch?v=dQw4w9WgXcQ&si=abc",
            "https://youtube.com/shorts/dQw4w9WgXcQ",
            "https://www.youtube.com/live/dQw4w9WgXcQ?feature=share",
            "dQw4w9WgXcQ",
        ] {
            assert_eq!(
                extract_youtube_video_id(sample).as_deref(),
                Some("dQw4w9WgXcQ"),
                "failed for {sample}"
            );
        }
        assert_eq!(extract_youtube_video_id("https://example.com/song.mp3"), None);
    }

    #[test]
    fn normalize_media_cache_key_is_deterministic_and_separates_audio_video() {
        let a = normalize_media_cache_key("yt", "https://youtu.be/dQw4w9WgXcQ", false);
        let a2 = normalize_media_cache_key(
            "yt",
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ&list=PL123",
            false,
        );
        let v = normalize_media_cache_key("yt", "dQw4w9WgXcQ", true);
        assert_eq!(a, "yt:a:dQw4w9WgXcQ");
        assert_eq!(a, a2);
        assert_eq!(v, "yt:v:dQw4w9WgXcQ");
        assert_ne!(a, v);

        let d1 = normalize_media_cache_key("direct", "https://cdn.example.com/file.mp4", true);
        let d2 = normalize_media_cache_key("direct", "https://cdn.example.com/file.mp4", false);
        assert_ne!(d1, d2);
        assert!(d1.starts_with("direct:v:"));
    }
}
