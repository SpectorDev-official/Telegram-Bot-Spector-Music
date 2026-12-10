use std::path::Path;
use std::sync::{Arc, LazyLock};
use std::time::Instant;

use ferogram::update::{CallbackQuery, IncomingMessage};
use regex::Regex;

use crate::bot_api::{ReplyTarget, RichMediaAttachment};
use crate::db::QueueItem;
use crate::emoji::{self, tag};
use crate::format::{escape_html, format_duration, html_mention, peer_to_bot_id};
use crate::handlers::controls;
use crate::markups::{Btn, add_helper_rows, player_rows};
use crate::media;
use crate::state::{AppState, PlaybackState, SearchCacheEntry, SelectionEntry, now_unix_f64};
use crate::telegram_helpers::{
    answer_callback, check_join_status, delete_chat_messages, ensure_helper_ready,
    fetch_single_user, has_group_player_permission, load_thumb_bytes, next_run_id, play_with_retry,
    safe_edit_rich, safe_edit_rich_with_media, safe_reply_rich, send_player_panel,
    send_search_photo_panel, spawn_panel_progress_updater,
};
use crate::texts;

static UNIFIED_PLAY_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^(پخش|play)\s+(.+)$").unwrap());
static URL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^https?://").unwrap());

fn build_search_buttons(prefix: &str, search_id: &str) -> Vec<Vec<Btn>> {
    let play_row = if prefix == "yt" {
        vec![
            Btn::cb_icon(emoji::MUSIC, "پخش موزیک", format!("yt_play|audio|{search_id}")),
            Btn::cb_icon(emoji::VIDEO, "پخش ویدیو", format!("yt_play|video|{search_id}")),
        ]
    } else {
        vec![Btn::cb_icon(
            emoji::MUSIC,
            "پخش موزیک",
            format!("{prefix}_play|{search_id}"),
        )]
    };
    vec![
        play_row,
        vec![
            Btn::cb_icon(emoji::LEFT, "قبلی", format!("{prefix}_nav|prev|{search_id}")),
            Btn::cb_icon(emoji::CLOSE, "بستن", format!("{prefix}_close|{search_id}")),
            Btn::cb_icon(emoji::RIGHT, "بعدی", format!("{prefix}_nav|next|{search_id}")),
        ],
    ]
}

fn search_meta<'a>(
    prefix: &str,
    track: &'a media::SearchTrack,
) -> (&'static str, Option<&'static str>, &'a str, Option<String>) {
    let dur = (track.duration > 0).then(|| format_duration(track.duration));
    match prefix {
        "yt" => ("یوتیوب", Some("کانال"), track.artist.as_str(), dur),
        "mz" => ("ملودی (ساندکلود)", Some("آپلودکننده"), track.artist.as_str(), dur),
        _ => ("جستجوی سریع موزیک", Some("خواننده/کانال"), track.artist.as_str(), dur),
    }
}

pub async fn handle_message(state: &Arc<AppState>, msg: &IncomingMessage) -> bool {
    let Some(text) = msg.text() else {
        return false;
    };
    if !msg.is_any_group() {
        return false;
    }
    let Some(caps) = UNIFIED_PLAY_RE.captures(text.trim()) else {
        return false;
    };
    let Some(user_id) = msg.sender_user_id() else {
        return true;
    };
    let Some(chat_id) = msg.peer_id().map(peer_to_bot_id) else {
        return true;
    };
    let reply = ReplyTarget::from_msg(msg);

    if !state.db.is_group_installed(chat_id).await {
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!(
                "<h4>{} ربات در این گروه نصب نشده است</h4><p>لطفا ابتدا مالک گروه دستور <code>نصب</code> را ارسال کند.</p>",
                tag(emoji::CLOSE)
            ),
            None,
        )
        .await;
        return true;
    }
    if !has_group_player_permission(state, chat_id, user_id, false).await {
        return true;
    }
    if !check_join_status(state, Some(chat_id), user_id, reply, true, true).await {
        return true;
    }

    let (ok, err_text, show_btn) = ensure_helper_ready(state, chat_id, true).await;
    if !ok {
        let rows = show_btn.then(add_helper_rows);
        safe_reply_rich(
            state,
            chat_id,
            reply,
            err_text.unwrap_or_default(),
            rows.as_deref(),
        )
        .await;
        return true;
    }

    let query_text = caps[2].trim();
    if query_text.is_empty() {
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!(
                "<h4>{} ورودی نامعتبر</h4><p>لطفا نام آهنگ یا لینک معتبر بعد از دستور <code>پخش</code> بنویسید.</p>",
                tag(emoji::CLOSE)
            ),
            None,
        )
        .await;
        return true;
    }

    let req_id = uuid::Uuid::new_v4().to_string()[..8].to_string();
    let now = now_unix_f64();
    let cutoff = now - 1800.0;

    {
        let mut sel = state.selection_cache.write().await;
        sel.retain(|_, v| v.created_unix >= cutoff);
        sel.insert(
            req_id.clone(),
            SelectionEntry {
                query: query_text.to_string(),
                user_id,
                trigger_msg_id: msg.id(),
                thread_id: reply.thread_id,
                created_unix: now,
            },
        );
    }
    {
        let mut sc = state.search_cache.write().await;
        sc.retain(|_, v| v.created_unix >= cutoff);
    }

    if URL_RE.is_match(query_text) {
        let rows = vec![
            vec![
                Btn::cb_icon(
                    emoji::MUSIC,
                    "پخش موزیک از لینک",
                    format!("direct_play|audio|{req_id}"),
                ),
                Btn::cb_icon(
                    emoji::VIDEO,
                    "پخش ویدیو از لینک",
                    format!("direct_play|video|{req_id}"),
                ),
            ],
            vec![Btn::cb_icon(
                emoji::CLOSE,
                "بستن",
                format!("dis_selection|{req_id}"),
            )],
        ];
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!(
                "<h4>{} لینک مستقیم شناسایی شد</h4><p><code>{}</code></p><p>فرمت پخش را انتخاب کنید:</p>",
                tag(emoji::LINK),
                escape_html(query_text)
            ),
            Some(&rows),
        )
        .await;
        return true;
    }

    let rows = vec![
        vec![
            Btn::cb_icon(emoji::TV, "یوتیوب", format!("select_source|yt|{req_id}")),
            Btn::cb_icon(
                emoji::MUSIC,
                "ملودی (ساندکلود)",
                format!("select_source|mz|{req_id}"),
            ),
        ],
        vec![Btn::cb_icon(
            emoji::BOLT,
            "جستجوی سریع موزیک",
            format!("select_source|md|{req_id}"),
        )],
        vec![Btn::cb_icon(
            emoji::CLOSE,
            "بستن",
            format!("dis_selection|{req_id}"),
        )],
    ];
    safe_reply_rich(
        state,
        chat_id,
        reply,
        format!(
            "<h4>{} جستجوی رسانه</h4><p>عبارت: <b>{}</b></p><p>پلتفرم مورد نظر برای جستجو را انتخاب کنید:</p>",
            tag(emoji::SEARCH),
            escape_html(query_text)
        ),
        Some(&rows),
    )
    .await;
    true
}

pub async fn handle_callback(state: &Arc<AppState>, query: &CallbackQuery) -> bool {
    let Some(data) = query.data() else {
        return false;
    };
    let Some(chat_id) = query.chat_peer.as_ref().map(peer_to_bot_id) else {
        return false;
    };
    let msg_id = query.message_id.unwrap_or(0);

    if let Some(req_id) = data.strip_prefix("dis_selection|") {
        let allowed = {
            let sel = state.selection_cache.read().await;
            sel.get(req_id).is_none_or(|e| e.user_id == query.user_id)
        };
        if !allowed {
            answer_callback(state, query, Some("شما دسترسی ندارید"), true).await;
            return true;
        }
        state.selection_cache.write().await.remove(req_id);
        answer_callback(state, query, None, false).await;
        let mention = user_mention_for(state, query.user_id).await;
        if msg_id != 0 {
            safe_edit_rich(
                state,
                chat_id,
                msg_id,
                format!("<i>منو توسط {mention} بسته شد.</i>"),
                None,
                true,
            )
            .await;
        }
        return true;
    }

    if let Some(rest) = data.strip_prefix("direct_play|")
        && let Some((mode, req_id)) = rest.split_once('|')
        && (mode == "audio" || mode == "video")
    {
        let entry = { state.selection_cache.read().await.get(req_id).cloned() };
        let Some(entry) = entry else {
            answer_callback(state, query, Some("❌ درخواست منقضی شده است."), true).await;
            return true;
        };
        if query.user_id != entry.user_id {
            answer_callback(state, query, Some("⛔ شما دسترسی ندارید!"), true).await;
            return true;
        }
        state.selection_cache.write().await.remove(req_id);
        let reply = ReplyTarget {
            message_id: (entry.trigger_msg_id != 0).then_some(entry.trigger_msg_id),
            thread_id: entry.thread_id,
        };
        let file_base = state.config.downloads_dir.join(format!("direct_{req_id}"));
        let dl_msg = format!(
            "<h4>{} در حال دریافت رسانه از لینک ...</h4>",
            tag(emoji::INBOX)
        );
        execute_external_play(
            state,
            query,
            chat_id,
            msg_id,
            reply,
            &entry.query,
            "رسانه لینک مستقیم",
            &file_base,
            mode == "video",
            "DirectLink",
            "منبع",
            "لینک مستقیم",
            &dl_msg,
        )
        .await;
        return true;
    }

    if let Some(rest) = data.strip_prefix("select_source|")
        && let Some((source, req_id)) = rest.split_once('|')
        && matches!(source, "yt" | "mz" | "md")
    {
        let entry = { state.selection_cache.read().await.get(req_id).cloned() };
        let Some(entry) = entry else {
            answer_callback(state, query, Some("❌ درخواست منقضی شده است."), true).await;
            return true;
        };
        if query.user_id != entry.user_id {
            answer_callback(state, query, Some("شما دسترسی ندارید"), true).await;
            return true;
        }
        let mod_settings = state.db.get_module_settings().await.unwrap_or_default();
        let enabled = match source {
            "yt" => mod_settings.yt,
            "mz" => mod_settings.mz,
            _ => mod_settings.md,
        };
        if !enabled {
            answer_callback(
                state,
                query,
                Some("• متاسفانه این بخش توسط مالک ربات موقت غیرفعال شده است!"),
                true,
            )
            .await;
            return true;
        }

        state.selection_cache.write().await.remove(req_id);
        answer_callback(state, query, None, false).await;

        let reply = ReplyTarget {
            message_id: (entry.trigger_msg_id != 0).then_some(entry.trigger_msg_id),
            thread_id: entry.thread_id,
        };

        let platform_name = match source {
            "yt" => "یوتیوب",
            "mz" => "ساندکلود (ملودی)",
            _ => "جستجوی سریع موزیک",
        };
        if msg_id != 0 {
            safe_edit_rich(
                state,
                chat_id,
                msg_id,
                format!(
                    "<h4>{} در حال جستجو در {platform_name} ...</h4><p>عبارت: <b>{}</b></p>",
                    tag(emoji::SEARCH),
                    escape_html(&entry.query)
                ),
                None,
                true,
            )
            .await;
        }

        let res = match source {
            "yt" => media::ytdlp_search(&format!("ytsearch8:{}", entry.query)).await,
            "mz" => media::ytdlp_search(&format!("scsearch8:{}", entry.query)).await,
            _ => {
                let first = media::ytdlp_search(&format!("scsearch8:{} audio", entry.query)).await;
                match first {
                    Ok(v) if !v.is_empty() => Ok(v),
                    Ok(_) => {
                        media::ytdlp_search(&format!("ytsearch8:{} official audio", entry.query))
                            .await
                    }
                    Err(e) => {
                        tracing::warn!(
                            query = %entry.query,
                            error = %e,
                            "SoundCloud quick search failed, falling back to YouTube"
                        );
                        media::ytdlp_search(&format!("ytsearch8:{} official audio", entry.query))
                            .await
                    }
                }
            }
        };

        match res {
            Ok(results) if results.is_empty() => {
                if msg_id != 0 {
                    safe_edit_rich(
                        state,
                        chat_id,
                        msg_id,
                        format!(
                            "<h4>{} نتیجه ای یافت نشد</h4><p>با عبارت دیگری دوباره جستجو کنید.</p>",
                            tag(emoji::CLOSE)
                        ),
                        None,
                        true,
                    )
                    .await;
                }
            }
            Ok(results) => {
                let search_id = uuid::Uuid::new_v4().to_string()[..8].to_string();
                let first = results[0].clone();
                let total = results.len();
                state.search_cache.write().await.insert(
                    search_id.clone(),
                    SearchCacheEntry {
                        results,
                        requester: query.user_id,
                        trigger_msg_id: entry.trigger_msg_id,
                        thread_id: entry.thread_id,
                        index: 0,
                        created_unix: now_unix_f64(),
                    },
                );
                let (src_lbl, art_lbl, artist, dur_str) = search_meta(source, &first);
                let rows = build_search_buttons(source, &search_id);
                if msg_id != 0 {
                    delete_chat_messages(&state.bot, chat_id, &[msg_id]).await;
                }
                send_search_photo_panel(
                    state,
                    chat_id,
                    reply,
                    first.image.as_deref(),
                    src_lbl,
                    &first.title,
                    art_lbl,
                    artist,
                    dur_str.as_deref(),
                    1,
                    total,
                    &rows,
                )
                .await;
            }
            Err(e) => {
                let err_html = crate::format::friendly_error(&e.to_string(), "جستجو");
                if msg_id != 0 {
                    safe_edit_rich(state, chat_id, msg_id, &err_html, None, true).await;
                } else {
                    safe_reply_rich(state, chat_id, reply, &err_html, None).await;
                }
            }
        }
        return true;
    }

    for prefix in ["yt", "mz", "md"] {
        let nav_prefix = format!("{prefix}_nav|");
        if let Some(rest) = data.strip_prefix(&nav_prefix)
            && let Some((action, search_id)) = rest.split_once('|')
            && (action == "next" || action == "prev")
        {
            handle_nav(state, query, chat_id, msg_id, prefix, action, search_id).await;
            return true;
        }
        let close_prefix = format!("{prefix}_close|");
        if let Some(search_id) = data.strip_prefix(&close_prefix) {
            handle_close(state, query, chat_id, msg_id, search_id).await;
            return true;
        }
    }

    if let Some(rest) = data.strip_prefix("yt_play|")
        && let Some((mode, search_id)) = rest.split_once('|')
        && (mode == "audio" || mode == "video")
    {
        let entry = { state.search_cache.read().await.get(search_id).cloned() };
        let Some(entry) = entry else {
            answer_callback(state, query, Some("❌ منقضی شده."), true).await;
            return true;
        };
        if query.user_id != entry.requester {
            answer_callback(
                state,
                query,
                Some("⛔ شما دسترسی ندارید! فقط درخواست کننده میتواند انتخاب کند."),
                true,
            )
            .await;
            return true;
        }
        state.search_cache.write().await.remove(search_id);
        let idx = entry.index;
        let item = entry.results[idx].clone();
        let reply = ReplyTarget {
            message_id: (entry.trigger_msg_id != 0).then_some(entry.trigger_msg_id),
            thread_id: entry.thread_id,
        };
        let file_base = state
            .config
            .downloads_dir
            .join(format!("yt_{search_id}_{idx}"));
        let dl_msg = format!(
            "<h4>{} در حال دریافت فایل از یوتیوب ...</h4>",
            tag(emoji::INBOX)
        );
        execute_external_play(
            state,
            query,
            chat_id,
            msg_id,
            reply,
            &item.url,
            &item.title,
            &file_base,
            mode == "video",
            "YouTube",
            "پلتفرم",
            "یوتیوب",
            &dl_msg,
        )
        .await;
        return true;
    }

    if let Some(search_id) = data.strip_prefix("mz_play|") {
        let entry = { state.search_cache.read().await.get(search_id).cloned() };
        let Some(entry) = entry else {
            answer_callback(state, query, Some("❌ منقضی شده."), true).await;
            return true;
        };
        if query.user_id != entry.requester {
            answer_callback(
                state,
                query,
                Some("⛔ شما دسترسی ندارید! فقط درخواست کننده میتواند انتخاب کند."),
                true,
            )
            .await;
            return true;
        }
        state.search_cache.write().await.remove(search_id);
        let idx = entry.index;
        let item = entry.results[idx].clone();
        let reply = ReplyTarget {
            message_id: (entry.trigger_msg_id != 0).then_some(entry.trigger_msg_id),
            thread_id: entry.thread_id,
        };
        let file_base = state
            .config
            .downloads_dir
            .join(format!("mz_{search_id}_{idx}"));
        let dl_msg = format!(
            "<h4>{} در حال دریافت موزیک از ملودی ...</h4>",
            tag(emoji::INBOX)
        );
        execute_external_play(
            state,
            query,
            chat_id,
            msg_id,
            reply,
            &item.url,
            &item.title,
            &file_base,
            false,
            "Melody",
            "خواننده/آپلودکننده",
            &item.artist,
            &dl_msg,
        )
        .await;
        return true;
    }

    if let Some(search_id) = data.strip_prefix("md_play|") {
        let entry = { state.search_cache.read().await.get(search_id).cloned() };
        let Some(entry) = entry else {
            answer_callback(state, query, Some("❌ منقضی شده."), true).await;
            return true;
        };
        if query.user_id != entry.requester {
            answer_callback(
                state,
                query,
                Some("⛔ شما دسترسی ندارید! فقط درخواست کننده میتواند انتخاب کند."),
                true,
            )
            .await;
            return true;
        }
        state.search_cache.write().await.remove(search_id);
        let idx = entry.index;
        let item = entry.results[idx].clone();
        let reply = ReplyTarget {
            message_id: (entry.trigger_msg_id != 0).then_some(entry.trigger_msg_id),
            thread_id: entry.thread_id,
        };
        let file_base = state
            .config
            .downloads_dir
            .join(format!("md_{search_id}_{idx}"));
        let dl_msg = format!(
            "<h4>{} در حال دریافت موزیک ...</h4>",
            tag(emoji::INBOX)
        );
        execute_external_play(
            state,
            query,
            chat_id,
            msg_id,
            reply,
            &item.url,
            &item.title,
            &file_base,
            false,
            "Music",
            "خواننده/کانال",
            &item.artist,
            &dl_msg,
        )
        .await;
        return true;
    }

    false
}

async fn handle_nav(
    state: &Arc<AppState>,
    query: &CallbackQuery,
    chat_id: i64,
    msg_id: i32,
    prefix: &str,
    action: &str,
    search_id: &str,
) {
    let (item, idx_one, total) = {
        let mut sc = state.search_cache.write().await;
        let Some(cache) = sc.get_mut(search_id) else {
            drop(sc);
            answer_callback(state, query, Some("❌ زمان جستجو تمام شده است."), true).await;
            return;
        };
        if query.user_id != cache.requester {
            drop(sc);
            answer_callback(state, query, Some("شما دسترسی به پنل ندارید"), true).await;
            return;
        }
        let len = cache.results.len();
        if len == 0 {
            return;
        }
        cache.index = if action == "next" {
            (cache.index + 1) % len
        } else {
            (cache.index + len - 1) % len
        };
        (cache.results[cache.index].clone(), cache.index + 1, len)
    };

    let (src_lbl, art_lbl, artist, dur_str) = search_meta(prefix, &item);
    let rows = build_search_buttons(prefix, search_id);

    if msg_id != 0 {
        let thumb = load_thumb_bytes(state, item.image.as_deref()).await;
        let html = texts::search_card_html(
            src_lbl,
            &item.title,
            art_lbl,
            artist,
            dur_str.as_deref(),
            idx_one,
            total,
            thumb.is_some(),
        );
        let media = thumb
            .map(|b| vec![RichMediaAttachment::photo_bytes("thumb", "thumb.jpg", b)])
            .unwrap_or_default();
        safe_edit_rich_with_media(state, chat_id, msg_id, html, &media, Some(&rows), false).await;
    }
    answer_callback(state, query, None, false).await;
}

async fn handle_close(
    state: &Arc<AppState>,
    query: &CallbackQuery,
    chat_id: i64,
    msg_id: i32,
    search_id: &str,
) {
    let entry_opt = {
        let sc = state.search_cache.read().await;
        sc.get(search_id).cloned()
    };
    if let Some(ref c) = entry_opt
        && c.requester != query.user_id
    {
        answer_callback(state, query, Some("شما دسترسی به پنل ندارید"), true).await;
        return;
    }
    state.search_cache.write().await.remove(search_id);
    answer_callback(state, query, None, false).await;
    if msg_id != 0 {
        delete_chat_messages(&state.bot, chat_id, &[msg_id]).await;
    }
    let mention = user_mention_for(state, query.user_id).await;
    let reply = entry_opt
        .map(|e| ReplyTarget {
            message_id: (e.trigger_msg_id != 0).then_some(e.trigger_msg_id),
            thread_id: e.thread_id,
        })
        .unwrap_or_default();
    let _ = safe_reply_rich(
        state,
        chat_id,
        reply,
        format!("<i>منو توسط {mention} بسته شد.</i>"),
        None,
    )
    .await;
}

#[allow(clippy::too_many_arguments)]
async fn execute_external_play(
    state: &Arc<AppState>,
    query: &CallbackQuery,
    chat_id: i64,
    callback_msg_id: i32,
    reply: ReplyTarget,
    media_url: &str,
    initial_title: &str,
    file_base: &Path,
    has_video: bool,
    source_tag: &str,
    meta_label: &str,
    meta_value: &str,
    downloading_html: &str,
) {
    let (ok, err_text, show_btn) = ensure_helper_ready(state, chat_id, true).await;
    if !ok {
        answer_callback(state, query, None, false).await;
        if callback_msg_id != 0 {
            delete_chat_messages(&state.bot, chat_id, &[callback_msg_id]).await;
        }
        let rows = show_btn.then(add_helper_rows);
        safe_reply_rich(
            state,
            chat_id,
            reply,
            err_text.unwrap_or_default(),
            rows.as_deref(),
        )
        .await;
        return;
    }

    if state.current_playing.read().await.contains_key(&chat_id) {
        let queue_mode = state
            .db
            .get_group(chat_id)
            .await
            .ok()
            .flatten()
            .is_some_and(|g| g.queue_mode);
        if !queue_mode {
            answer_callback(state, query, Some("رسانه ی دیگری درحال پخش میباشد ."), true).await;
            return;
        }
    }

    answer_callback(state, query, None, false).await;
    if callback_msg_id != 0 {
        delete_chat_messages(&state.bot, chat_id, &[callback_msg_id]).await;
    }

    let Some(status_msg_id) =
        safe_reply_rich(state, chat_id, reply, downloading_html, None).await
    else {
        return;
    };

    let _ = tokio::fs::create_dir_all(&state.config.downloads_dir).await;

    let dl = match media::ytdlp_download(media_url, file_base, has_video).await {
        Ok(d) => d,
        Err(e) => {
            safe_edit_rich(
                state,
                chat_id,
                status_msg_id,
                crate::format::friendly_error(&e.to_string(), "دریافت و پخش"),
                None,
                true,
            )
            .await;
            return;
        }
    };

    let file_path_str = dl.file_path.to_string_lossy().to_string();
    let title = if initial_title == "رسانه لینک مستقیم" && !dl.title.is_empty() {
        dl.title.clone()
    } else {
        initial_title.to_string()
    };
    let duration = if dl.duration > 0 {
        dl.duration
    } else {
        media::get_media_duration(&dl.file_path).await as i64
    };
    let requester_mention = user_mention_for(state, query.user_id).await;

    let lock = state.chat_lock(chat_id).await;
    let _guard = lock.lock().await;

    if state.current_playing.read().await.contains_key(&chat_id) {
        let queue_mode = state
            .db
            .get_group(chat_id)
            .await
            .ok()
            .flatten()
            .is_some_and(|g| g.queue_mode);
        if !queue_mode {
            drop(_guard);
            let _ = tokio::fs::remove_file(&dl.file_path).await;
            safe_edit_rich(
                state,
                chat_id,
                status_msg_id,
                format!(
                    "<h4>{} امکان پخش هم زمان نیست</h4><p>رسانه دیگری در حال پخش است و لیست انتظار خاموش می باشد.</p>",
                    tag(emoji::WARN)
                ),
                None,
                true,
            )
            .await;
            return;
        }

        let item = QueueItem {
            path: file_path_str,
            title,
            duration,
            has_video,
            track_type: source_tag.to_string(),
            requester_id: Some(query.user_id),
            requester_name: Some(requester_mention),
            size_str: Some(source_tag.to_string()),
            download_url: Some(media_url.to_string()),
            file_id: None,
        };
        let _ = state.db.push_group_queue(chat_id, &item).await;
        let current_queue = state
            .db
            .get_group(chat_id)
            .await
            .ok()
            .flatten()
            .map(|g| g.queue)
            .unwrap_or_default();
        drop(_guard);
        let names: Vec<String> = current_queue
            .iter()
            .map(|q| {
                if q.title.is_empty() {
                    String::from("فایل مدیا")
                } else {
                    q.title.clone()
                }
            })
            .collect();
        safe_edit_rich(
            state,
            chat_id,
            status_msg_id,
            format!(
                "<h4>{} درخواست شما در صف ثبت شد</h4><p>پس از پایان پخش فعلی به صورت خودکار پخش می شود.</p>{}",
                tag(emoji::NOTE),
                texts::queue_list_html(&names)
            ),
            None,
            true,
        )
        .await;
        controls::update_interface(state, chat_id, true).await;
        return;
    }

    safe_edit_rich(
        state,
        chat_id,
        status_msg_id,
        format!(
            "<h4>{} آماده سازی پخش در ویس چت ...</h4>",
            tag(emoji::REPLAY)
        ),
        None,
        true,
    )
    .await;

    if let Err(e) = play_with_retry(state, chat_id, &file_path_str, true).await {
        drop(_guard);
        let _ = tokio::fs::remove_file(&dl.file_path).await;
        let user_msg = crate::format::friendly_error(&e, "پخش رسانه");
        let low = e.to_lowercase();
        if [
            "channel_invalid",
            "channel_private",
            "chat_admin_required",
            "banned",
            "usernotparticipant",
        ]
        .iter()
        .any(|k| low.contains(k))
        {
            delete_chat_messages(&state.bot, chat_id, &[status_msg_id]).await;
            safe_reply_rich(state, chat_id, reply, &user_msg, Some(&add_helper_rows())).await;
            return;
        }
        if safe_edit_rich(state, chat_id, status_msg_id, &user_msg, None, true)
            .await
            .is_none()
        {
            safe_reply_rich(state, chat_id, reply, &user_msg, None).await;
        }
        return;
    }

    let active_hid = state
        .resolve_helper_for_chat(chat_id)
        .await
        .map(|h| h.user_id)
        .unwrap_or(0);
    let run_id = next_run_id();
    let heading = String::from("موزیک در حال پخش میباشد");
    let pb = PlaybackState {
        path: file_path_str,
        title: title.clone(),
        duration,
        size_str: source_tag.to_string(),
        started_at: Instant::now(),
        start_unix: now_unix_f64(),
        offset: 0,
        panel_msg_id: None,
        panel_collapsed: false,
        panel_heading: heading.clone(),
        panel_source_label: meta_label.to_string(),
        panel_source_value: meta_value.to_string(),
        panel_requester_html: requester_mention.clone(),
        helper_id: active_hid,
        is_muted: false,
        is_paused: false,
        volume: 100,
        speed: 1.0,
        is_looping: false,
        requester_id: Some(query.user_id),
        run_id,
        has_video,
        download_url: Some(media_url.to_string()),
        telegram_source: None,
        legacy_file_id: None,
        platform_label: meta_value.to_string(),
        suppress_end_until: now_unix_f64() + 2.0,
    };
    state.current_playing.write().await.insert(chat_id, pb);
    drop(_guard);

    let rows = player_rows(chat_id, duration, 0, false, 100, false, false, 0, false);
    if let Some(pid) = send_player_panel(
        state,
        chat_id,
        reply,
        &heading,
        &title,
        meta_label,
        meta_value,
        &requester_mention,
        &rows,
    )
    .await
    {
        let mut map = state.current_playing.write().await;
        if let Some(entry) = map.get_mut(&chat_id)
            && entry.run_id == run_id
        {
            entry.panel_msg_id = Some(pid);
        }
    }
    delete_chat_messages(&state.bot, chat_id, &[status_msg_id]).await;
    spawn_panel_progress_updater(state.clone(), chat_id, run_id);
}

async fn user_mention_for(state: &AppState, user_id: i64) -> String {
    match fetch_single_user(&state.bot, user_id.into()).await {
        Some(u) => html_mention(u.id, u.first_name.as_deref().unwrap_or("کاربر")),
        None => html_mention(user_id, "کاربر"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_unified_play_and_urls() {
        assert!(UNIFIED_PLAY_RE.is_match("پخش شادمهر"));
        assert!(UNIFIED_PLAY_RE.is_match("Play https://youtu.be/abc123"));
        assert!(!UNIFIED_PLAY_RE.is_match("پخش"));
        assert!(URL_RE.is_match("https://www.youtube.com/watch?v=123"));
        assert!(!URL_RE.is_match("shadmehr"));
    }

    #[test]
    fn search_buttons_have_video_option_only_for_youtube() {
        let yt = build_search_buttons("yt", "abc");
        assert_eq!(yt[0].len(), 2);
        let mz = build_search_buttons("mz", "abc");
        assert_eq!(mz[0].len(), 1);
    }
}
