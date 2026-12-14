use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::time::Duration;

use anyhow::{Result, anyhow};
use ferogram::InputMessage;
use regex::Regex;
use reqwest::header::{CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_TYPE, COOKIE, SET_COOKIE, USER_AGENT};
use serde_json::Value;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

use crate::bot_api::ReplyTarget;
use crate::cinema;
use crate::db::MediaCacheEntry;
use crate::emoji::{self, TgIcon, tag};
use crate::format::{escape_html, format_hhmmss, friendly_error};
use crate::markups::Btn;
use crate::media;
use crate::media_delivery::{
    copy_cached_telegram_message, ensure_uploadable_audio_path, extract_youtube_video_id,
    probe_video_geometry, remux_to_mp4_if_needed, send_media_to_archive_or_direct,
    upload_optional_thumb,
};
use crate::state::{AppState, now_unix_f64};
use crate::telegram_helpers::{delete_chat_messages, safe_reply_rich};

const BROWSER_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const TELEGRAM_MAX_PHOTO_BYTES: u64 = 9_500_000;
const MAX_HTML_INSPECT_BYTES: usize = 512 * 1024;

static URL_FIND_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)https?://[^\s<>"']+"#).expect("url regex"));
static GDRIVE_FILE_PATH_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"/file/d/([A-Za-z0-9_-]{10,})").expect("gdrive file path regex"));
static GDOCS_PATH_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"/(document|spreadsheets|presentation)/d/([A-Za-z0-9_-]{10,})")
        .expect("gdocs path regex")
});
static HIDDEN_INPUT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)<input[^>]+type=["']hidden["'][^>]*>"#).expect("hidden input regex")
});
static ATTR_NAME_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)name=["']([^"']+)["']"#).expect("attr name regex"));
static ATTR_VALUE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)value=["']([^"']*)["']"#).expect("attr value regex"));
static FORM_ACTION_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)<form[^>]+id=["']download-form["'][^>]+action=["']([^"']+)["']"#)
        .expect("form action regex")
});
static MEDIAFIRE_DIRECT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"https?://download\d*\.mediafire\.com/[^"'<>\s]+"#).expect("mediafire regex")
});

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DownloadMode {
    Auto,
    Video,
    Audio,
    Document,
}

impl DownloadMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Video => "video",
            Self::Audio => "audio",
            Self::Document => "file",
        }
    }

    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "auto" => Some(Self::Auto),
            "video" => Some(Self::Video),
            "audio" => Some(Self::Audio),
            "file" | "doc" | "document" => Some(Self::Document),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkKind {
    GoogleDrive { file_id: String },
    GoogleDocs {
        doc_type: &'static str,
        file_id: String,
        export_fmt: &'static str,
        ext: &'static str,
    },
    Dropbox,
    MediaFire,
    GitHubBlob,
    OneDrive,
    YouTube { video_id: String },
    AudioPlatform { label: &'static str },
    SocialMedia { label: &'static str },
    DirectFile,
    Unknown,
}

impl LinkKind {
    pub fn label_fa(&self) -> &'static str {
        match self {
            Self::GoogleDrive { .. } => "گوگل درایو",
            Self::GoogleDocs { doc_type, .. } => match *doc_type {
                "spreadsheets" => "گوگل شیتس",
                "presentation" => "گوگل اسلایدز",
                _ => "گوگل داکس",
            },
            Self::Dropbox => "دراپ‌باکس",
            Self::MediaFire => "مدیافایر",
            Self::GitHubBlob => "گیت‌هاب",
            Self::OneDrive => "وان‌درایو",
            Self::YouTube { .. } => "یوتیوب",
            Self::AudioPlatform { label } => label,
            Self::SocialMedia { label } => label,
            Self::DirectFile => "لینک مستقیم",
            Self::Unknown => "دانلودر هوشمند",
        }
    }

    pub fn source_tag(&self) -> &'static str {
        match self {
            Self::GoogleDrive { .. } => "gdrive",
            Self::GoogleDocs { .. } => "gdocs",
            Self::Dropbox => "dropbox",
            Self::MediaFire => "mediafire",
            Self::GitHubBlob => "github",
            Self::OneDrive => "onedrive",
            Self::YouTube { .. } => "yt",
            Self::AudioPlatform { .. } => "audio_site",
            Self::SocialMedia { .. } => "social",
            Self::DirectFile | Self::Unknown => "udl",
        }
    }

    /// Returns true when the user benefits from choosing Video vs Audio (MP3) before downloading.
    pub fn should_offer_format_choice(&self) -> bool {
        matches!(self, Self::YouTube { .. } | Self::SocialMedia { .. })
    }
}

/// Removes an entire temporary working directory on drop.
struct TempDirCleanup(PathBuf);

impl Drop for TempDirCleanup {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DetectedMediaKind {
    Video,
    Audio,
    Animation,
    Photo,
    Document,
}

#[derive(Debug, Clone)]
struct DownloadedItem {
    file_path: PathBuf,
    display_title: String,
    performer: String,
    duration_secs: i64,
    thumb_url: Option<String>,
    content_type: Option<String>,
}

/// Extracts the first `http://` or `https://` URL from arbitrary text.
pub fn extract_first_url(text: &str) -> Option<String> {
    let m = URL_FIND_RE.find(text)?;
    let mut s = m.as_str().trim();
    while let Some(last) = s.chars().last() {
        let should_trim = match last {
            '.' | ',' | ';' | ':' | '!' | '?' => true,
            ')' => s.matches(')').count() > s.matches('(').count(),
            ']' => s.matches(']').count() > s.matches('[').count(),
            '}' => s.matches('}').count() > s.matches('{').count(),
            _ => false,
        };
        if should_trim {
            s = &s[..s.len() - last.len_utf8()];
        } else {
            break;
        }
    }
    if s.starts_with("http://") || s.starts_with("https://") {
        Some(s.to_string())
    } else {
        None
    }
}

/// Parses optional leading mode keyword before a URL, e.g. `صوت https://...`, `ویدیو https://...`, `فایل https://...`.
pub fn parse_mode_and_url(raw: &str) -> Option<(Option<DownloadMode>, String)> {
    let trimmed = raw.trim();
    let mut mode = None;
    let mut rest = trimmed;
    if let Some((first, tail)) = trimmed.split_once(char::is_whitespace) {
        let f = first.trim().to_ascii_lowercase();
        let parsed_mode = match f.as_str() {
            "صوت" | "صوتی" | "موزیک" | "آهنگ" | "mp3" | "audio" => Some(DownloadMode::Audio),
            "ویدیو" | "ویدئو" | "فیلم" | "mp4" | "video" => Some(DownloadMode::Video),
            "فایل" | "سند" | "file" | "doc" => Some(DownloadMode::Document),
            _ => None,
        };
        if let Some(m) = parsed_mode {
            mode = Some(m);
            rest = tail.trim();
        }
    }
    let url = extract_first_url(rest)?;
    Some((mode, url))
}

/// Classifies a URL into cloud storage, social media, direct file, or unknown web URL.
pub fn classify_url(raw_url: &str) -> LinkKind {
    let Ok(parsed) = reqwest::Url::parse(raw_url.trim()) else {
        return LinkKind::Unknown;
    };
    let host = parsed.host_str().unwrap_or("").to_ascii_lowercase();
    let path = parsed.path();

    if let Some(yt_id) = extract_youtube_video_id(raw_url)
        && (host.contains("youtube.com") || host.contains("youtu.be"))
    {
        return LinkKind::YouTube { video_id: yt_id };
    }

    if (host == "drive.google.com" || host == "drive.usercontent.google.com")
        && let Some(id) = extract_gdrive_file_id(&parsed)
    {
        return LinkKind::GoogleDrive { file_id: id };
    }

    if host == "docs.google.com"
        && let Some(caps) = GDOCS_PATH_RE.captures(path)
    {
        let (doc_type, export_fmt, ext) = match &caps[1] {
            "spreadsheets" => ("spreadsheets", "xlsx", "xlsx"),
            "presentation" => ("presentation", "pptx", "pptx"),
            _ => ("document", "pdf", "pdf"),
        };
        return LinkKind::GoogleDocs {
            doc_type,
            file_id: caps[2].to_string(),
            export_fmt,
            ext,
        };
    }

    if host.ends_with("dropbox.com") || host == "dl.dropboxusercontent.com" {
        return LinkKind::Dropbox;
    }

    if host.ends_with("mediafire.com") {
        return LinkKind::MediaFire;
    }

    if host == "github.com" && path.contains("/blob/") {
        return LinkKind::GitHubBlob;
    }

    if host == "1drv.ms" || host.ends_with("onedrive.live.com") {
        return LinkKind::OneDrive;
    }

    if host.ends_with("soundcloud.com") || host == "snd.sc" {
        return LinkKind::AudioPlatform {
            label: "ساندکلود",
        };
    }
    if host.ends_with("bandcamp.com") {
        return LinkKind::AudioPlatform { label: "بندکمپ" };
    }

    let social_match: Option<&'static str> = if host.ends_with("instagram.com") || host == "instagr.am" {
        Some("اینستاگرام")
    } else if host.ends_with("tiktok.com") {
        Some("تیک‌تاک")
    } else if host.ends_with("twitter.com") || host.ends_with("x.com") || host == "t.co" {
        Some("ایکس (توییتر)")
    } else if host.ends_with("aparat.com") {
        Some("آپارات")
    } else if host.ends_with("reddit.com") || host == "v.redd.it" || host == "redd.it" {
        Some("ردیت")
    } else if host.ends_with("twitch.tv") {
        Some("توییچ")
    } else if host.ends_with("facebook.com") || host == "fb.watch" || host == "fb.com" {
        Some("فیسبوک")
    } else if host.ends_with("vimeo.com") {
        Some("ویمئو")
    } else if host.ends_with("dailymotion.com") || host == "dai.ly" {
        Some("دیلی‌موشن")
    } else if host.ends_with("pinterest.com") || host == "pin.it" {
        Some("پینترست")
    } else if host.ends_with("bilibili.com") || host == "b23.tv" {
        Some("بیلی‌بیلی")
    } else if host.ends_with("vk.com") || host.ends_with("vkvideo.ru") {
        Some("وی‌کی")
    } else if host.ends_with("streamable.com") {
        Some("استریم‌ایبل")
    } else {
        None
    };

    if let Some(label) = social_match {
        return LinkKind::SocialMedia { label };
    }

    if let Some(ext) = extension_from_url_path(path)
        && is_known_direct_file_ext(&ext)
    {
        return LinkKind::DirectFile;
    }

    LinkKind::Unknown
}

fn extract_gdrive_file_id(url: &reqwest::Url) -> Option<String> {
    if let Some(caps) = GDRIVE_FILE_PATH_RE.captures(url.path()) {
        return Some(caps[1].to_string());
    }
    for (k, v) in url.query_pairs() {
        if k == "id" {
            let trimmed = v.trim();
            if trimmed.len() >= 10
                && trimmed
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

/// Rewrites cloud file preview URLs (Dropbox, GitHub blob, Google Docs, OneDrive) into direct download URLs.
pub fn rewrite_cloud_url(raw_url: &str, kind: &LinkKind) -> String {
    match kind {
        LinkKind::GoogleDocs {
            doc_type,
            file_id,
            export_fmt,
            ..
        } => format!(
            "https://docs.google.com/{doc_type}/d/{file_id}/export?format={export_fmt}"
        ),
        LinkKind::Dropbox => {
            if let Ok(mut parsed) = reqwest::Url::parse(raw_url) {
                let pairs: Vec<(String, String)> = parsed
                    .query_pairs()
                    .filter(|(k, _)| k != "dl" && k != "raw")
                    .map(|(k, v)| (k.into_owned(), v.into_owned()))
                    .collect();
                {
                    let mut qp = parsed.query_pairs_mut();
                    qp.clear();
                    for (k, v) in pairs {
                        qp.append_pair(&k, &v);
                    }
                    qp.append_pair("dl", "1");
                }
                return parsed.to_string();
            }
            raw_url.to_string()
        }
        LinkKind::GitHubBlob => {
            if let Ok(parsed) = reqwest::Url::parse(raw_url) {
                let path = parsed.path().replacen("/blob/", "/", 1);
                return format!("https://raw.githubusercontent.com{path}");
            }
            raw_url.to_string()
        }
        LinkKind::OneDrive => {
            if let Ok(mut parsed) = reqwest::Url::parse(raw_url)
                && parsed.host_str().is_some_and(|h| h.ends_with("onedrive.live.com"))
            {
                let has_dl = parsed.query_pairs().any(|(k, _)| k == "download");
                if !has_dl {
                    parsed.query_pairs_mut().append_pair("download", "1");
                }
                return parsed.to_string();
            }
            raw_url.to_string()
        }
        _ => raw_url.to_string(),
    }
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

/// Produces a stable, collision-resistant cache key for any URL and download mode.
pub fn normalize_universal_cache_key(raw_url: &str, mode: DownloadMode) -> String {
    let kind = classify_url(raw_url);
    let m = mode.as_str();
    match &kind {
        LinkKind::YouTube { video_id } => {
            let short_m = match mode {
                DownloadMode::Audio => "a",
                DownloadMode::Video => "v",
                _ => m,
            };
            format!("yt:{short_m}:{video_id}")
        }
        LinkKind::GoogleDrive { file_id } => format!("gdrive:{m}:{file_id}"),
        LinkKind::GoogleDocs {
            doc_type, file_id, ..
        } => format!("gdocs:{m}:{doc_type}:{file_id}"),
        _ => format!("{}:{m}:{}", kind.source_tag(), fnv1a_128_hex(raw_url.trim())),
    }
}

fn is_forbidden_ipv4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_documentation()
        || ip.is_unspecified()
        || ip.is_multicast()
        || (o[0] == 100 && (64..=127).contains(&o[1])) // CGNAT 100.64.0.0/10
        || o[0] == 0
}

fn is_forbidden_ipv6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_forbidden_ipv4(v4);
    }
    let seg0 = ip.segments()[0];
    ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        || (seg0 & 0xfe00) == 0xfc00 // Unique local fc00::/7
        || (seg0 & 0xffc0) == 0xfe80 // Link-local fe80::/10
}

fn is_forbidden_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_forbidden_ipv4(v4),
        IpAddr::V6(v6) => is_forbidden_ipv6(v6),
    }
}

/// Validates that a URL uses http/https and resolves only to public Internet IPs (blocks SSRF).
pub async fn validate_public_url(raw_url: &str) -> Result<reqwest::Url> {
    let parsed = reqwest::Url::parse(raw_url.trim())
        .map_err(|_| anyhow!("لینک وارد شده معتبر نیست."))?;
    let scheme = parsed.scheme();
    if scheme != "http" && scheme != "https" {
        return Err(anyhow!("فقط لینک‌های HTTP و HTTPS پشتیبانی می‌شوند."));
    }
    let host = parsed
        .host_str()
        .ok_or_else(|| anyhow!("آدرس دامنه در لینک مشخص نیست."))?
        .to_ascii_lowercase();
    if host == "localhost"
        || host.ends_with(".localhost")
        || host.ends_with(".local")
        || host.ends_with(".internal")
    {
        return Err(anyhow!("دانلود از آدرس‌های داخلی و محلی مجاز نیست."));
    }
    if let Ok(ip) = host.trim_matches(|c| c == '[' || c == ']').parse::<IpAddr>() {
        if is_forbidden_ip(ip) {
            return Err(anyhow!("دانلود از آدرس‌های شبکه خصوصی یا محلی مجاز نیست."));
        }
        return Ok(parsed);
    }
    let port = parsed.port_or_known_default().unwrap_or(443);
    let resolved = tokio::time::timeout(
        Duration::from_secs(8),
        tokio::net::lookup_host((host.as_str(), port)),
    )
    .await
    .map_err(|_| anyhow!("بررسی آدرس دامنه زمان‌بر شد؛ دوباره تلاش کنید."))?
    .map_err(|_| anyhow!("دامنه این لینک قابل دسترس یا معتبر نیست."))?;

    let mut found_any = false;
    for addr in resolved {
        found_any = true;
        if is_forbidden_ip(addr.ip()) {
            return Err(anyhow!("دانلود از آدرس‌های شبکه خصوصی یا محلی مجاز نیست."));
        }
    }
    if !found_any {
        return Err(anyhow!("آدرس دامنه این لینک پیدا نشد."));
    }
    Ok(parsed)
}

fn extension_from_url_path(path: &str) -> Option<String> {
    let seg = path.rsplit('/').next()?;
    let (_, ext) = seg.rsplit_once('.')?;
    let clean = ext.trim().to_ascii_lowercase();
    if !clean.is_empty() && clean.len() <= 10 && clean.bytes().all(|b| b.is_ascii_alphanumeric()) {
        Some(clean)
    } else {
        None
    }
}

fn is_known_direct_file_ext(ext: &str) -> bool {
    matches!(
        ext,
        // Video
        "mp4" | "mkv" | "webm" | "mov" | "avi" | "m4v" | "flv" | "wmv" | "ts" | "3gp"
        // Audio
        | "mp3" | "m4a" | "flac" | "wav" | "ogg" | "opus" | "aac" | "wma" | "aiff"
        // Images
        | "jpg" | "jpeg" | "png" | "webp" | "gif" | "bmp" | "svg" | "ico" | "heic" | "avif"
        // Documents & Ebooks
        | "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "odt" | "ods" | "odp"
        | "txt" | "csv" | "json" | "xml" | "yaml" | "yml" | "md" | "rtf" | "epub" | "mobi"
        | "srt" | "ass" | "vtt"
        // Archives & Binaries
        | "zip" | "rar" | "7z" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "zst"
        | "apk" | "xapk" | "ipa" | "exe" | "msi" | "dmg" | "pkg" | "deb" | "rpm" | "appimage"
        | "iso" | "img" | "bin" | "ttf" | "otf" | "woff" | "woff2"
    )
}

fn is_video_ext(ext: &str) -> bool {
    matches!(ext, "mp4" | "mkv" | "webm" | "mov" | "avi" | "m4v" | "flv" | "wmv" | "3gp")
}

fn is_audio_ext(ext: &str) -> bool {
    matches!(ext, "mp3" | "m4a" | "flac" | "wav" | "ogg" | "opus" | "aac" | "wma")
}

fn is_photo_ext(ext: &str) -> bool {
    matches!(ext, "jpg" | "jpeg" | "png" | "webp")
}

fn ext_from_content_type(ct: &str) -> Option<&'static str> {
    let mime = ct.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    match mime.as_str() {
        "video/mp4" => Some("mp4"),
        "video/x-matroska" => Some("mkv"),
        "video/webm" => Some("webm"),
        "video/quicktime" => Some("mov"),
        "video/x-msvideo" => Some("avi"),
        "audio/mpeg" => Some("mp3"),
        "audio/mp4" | "audio/x-m4a" => Some("m4a"),
        "audio/flac" | "audio/x-flac" => Some("flac"),
        "audio/wav" | "audio/x-wav" => Some("wav"),
        "audio/ogg" | "application/ogg" => Some("ogg"),
        "audio/opus" => Some("opus"),
        "audio/aac" => Some("aac"),
        "image/jpeg" | "image/jpg" => Some("jpg"),
        "image/png" => Some("png"),
        "image/webp" => Some("webp"),
        "image/gif" => Some("gif"),
        "image/svg+xml" => Some("svg"),
        "application/pdf" => Some("pdf"),
        "application/zip" | "application/x-zip-compressed" => Some("zip"),
        "application/x-rar-compressed" | "application/vnd.rar" => Some("rar"),
        "application/x-7z-compressed" => Some("7z"),
        "application/gzip" | "application/x-gzip" => Some("gz"),
        "application/x-tar" => Some("tar"),
        "application/vnd.android.package-archive" => Some("apk"),
        "application/msword" => Some("doc"),
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document" => Some("docx"),
        "application/vnd.ms-excel" => Some("xls"),
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" => Some("xlsx"),
        "application/vnd.ms-powerpoint" => Some("ppt"),
        "application/vnd.openxmlformats-officedocument.presentationml.presentation" => Some("pptx"),
        "application/epub+zip" => Some("epub"),
        "application/json" => Some("json"),
        "text/plain" => Some("txt"),
        "text/csv" => Some("csv"),
        _ => None,
    }
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Extracts filename from HTTP `Content-Disposition` header (supports RFC 5987 `filename*=UTF-8''...` and `filename="..."`).
pub fn parse_content_disposition_filename(header_val: &str) -> Option<String> {
    for part in header_val.split(';') {
        let p = part.trim();
        let low = p.to_ascii_lowercase();
        if let Some(rest) = low.strip_prefix("filename*=") {
            let orig = &p[p.len() - rest.len()..];
            let unquoted = orig.trim().trim_matches('"');
            let encoded = if let Some((_, rhs)) = unquoted.split_once("''") {
                rhs
            } else {
                unquoted
            };
            let decoded = percent_decode(encoded);
            if !decoded.trim().is_empty() {
                return Some(decoded);
            }
        }
    }
    for part in header_val.split(';') {
        let p = part.trim();
        let low = p.to_ascii_lowercase();
        if let Some(rest) = low.strip_prefix("filename=") {
            let orig = &p[p.len() - rest.len()..];
            let unquoted = orig.trim().trim_matches('"').trim_matches('\'');
            let decoded = percent_decode(unquoted);
            if !decoded.trim().is_empty() {
                return Some(decoded);
            }
        }
    }
    None
}

/// Sanitizes a filename so it is safe on Linux filesystems while preserving Persian/Unicode characters and extension.
pub fn sanitize_filename(raw: &str, fallback_ext: Option<&str>) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or(raw).trim();
    let mut cleaned: String = base
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                '_'
            } else {
                c
            }
        })
        .collect();
    cleaned = cleaned.trim().trim_matches('.').to_string();
    if cleaned.is_empty() {
        cleaned = String::from("downloaded_file");
    }

    // Split stem and extension to keep length reasonable while preserving extension.
    let (stem, ext) = match cleaned.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() && !e.is_empty() && e.len() <= 10 && e.chars().all(|c| c.is_ascii_alphanumeric()) => {
            (s.to_string(), Some(e.to_ascii_lowercase()))
        }
        _ => (cleaned, fallback_ext.map(str::to_ascii_lowercase)),
    };

    let stem_short: String = stem.chars().take(90).collect::<String>().trim().to_string();
    let stem_final = if stem_short.is_empty() {
        String::from("downloaded_file")
    } else {
        stem_short
    };
    match ext {
        Some(e) if !e.is_empty() => format!("{stem_final}.{e}"),
        _ => stem_final,
    }
}

fn format_bytes_human(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

fn collect_cookie_header(resp: &reqwest::Response) -> Option<String> {
    let mut pairs = Vec::new();
    for val in resp.headers().get_all(SET_COOKIE) {
        if let Ok(s) = val.to_str()
            && let Some(first) = s.split(';').next()
        {
            let trimmed = first.trim();
            if !trimmed.is_empty() && trimmed.contains('=') {
                pairs.push(trimmed.to_string());
            }
        }
    }
    if pairs.is_empty() {
        None
    } else {
        Some(pairs.join("; "))
    }
}

/// Parses Google Drive's large-file virus-scan confirmation HTML page into the final download URL.
pub fn parse_gdrive_confirm_url(html: &str, file_id: &str) -> Option<String> {
    let action = FORM_ACTION_RE
        .captures(html)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().replace("&amp;", "&"))
        .unwrap_or_else(|| String::from("https://drive.usercontent.google.com/download"));

    let mut params: Vec<(String, String)> = Vec::new();
    for m in HIDDEN_INPUT_RE.find_iter(html) {
        let tag = m.as_str();
        if let Some(name) = ATTR_NAME_RE.captures(tag).and_then(|c| c.get(1)) {
            let val = ATTR_VALUE_RE
                .captures(tag)
                .and_then(|c| c.get(1))
                .map(|v| v.as_str().to_string())
                .unwrap_or_default();
            params.push((name.as_str().to_string(), val));
        }
    }

    if !params.is_empty() {
        let mut parsed = reqwest::Url::parse(&action).ok()?;
        {
            let mut qp = parsed.query_pairs_mut();
            let has_id = params.iter().any(|(k, _)| k == "id");
            for (k, v) in &params {
                qp.append_pair(k, v);
            }
            if !has_id {
                qp.append_pair("id", file_id);
            }
        }
        return Some(parsed.to_string());
    }

    // Fallback: look for confirm=<token> in href or script.
    if let Some(idx) = html.find("confirm=") {
        let rest = &html[idx + "confirm=".len()..];
        let token: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .collect();
        if !token.is_empty() {
            return Some(format!(
                "https://drive.usercontent.google.com/download?id={file_id}&export=download&confirm={token}"
            ));
        }
    }
    None
}

fn classify_gdrive_html_error(html: &str) -> String {
    let low = html.to_ascii_lowercase();
    if low.contains("accounts.google.com")
        || low.contains("servicelogin")
        || low.contains("access denied")
        || low.contains("request access")
        || low.contains("you need access")
    {
        return String::from(
            "این فایل گوگل‌درایو خصوصی است؛ ابتدا دسترسی لینک را روی «Anyone with the link» قرار دهید.",
        );
    }
    if low.contains("quota exceeded") || low.contains("too many users have viewed or downloaded") {
        return String::from(
            "سقف دانلود روزانه این فایل در گوگل‌درایو پر شده است؛ مدتی دیگر تلاش کنید.",
        );
    }
    if low.contains("404") || low.contains("not found") || low.contains("sorry, the file you have requested does not exist") {
        return String::from("این فایل در گوگل‌درایو پیدا نشد یا حذف شده است.");
    }
    String::from("گوگل‌درایو اجازه دانلود مستقیم این لینک را نداد (ممکن است لینک پوشه یا فایل خصوصی باشد).")
}

async fn read_bounded_html(mut resp: reqwest::Response) -> String {
    let mut buf = Vec::new();
    while let Ok(Some(chunk)) = resp.chunk().await {
        let remain = MAX_HTML_INSPECT_BYTES.saturating_sub(buf.len());
        if remain == 0 {
            break;
        }
        let take = chunk.len().min(remain);
        buf.extend_from_slice(&chunk[..take]);
    }
    String::from_utf8_lossy(&buf).into_owned()
}

async fn stream_response_to_dir(
    mut resp: reqwest::Response,
    out_dir: &Path,
    fallback_url: &str,
    forced_ext: Option<&str>,
    max_bytes: u64,
) -> Result<DownloadedItem> {
    if !resp.status().is_success() {
        return Err(anyhow!(
            "سرور فایل کد خطای {} برگرداند.",
            resp.status().as_u16()
        ));
    }

    if let Some(len) = resp
        .headers()
        .get(CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.trim().parse::<u64>().ok())
        && len > max_bytes
    {
        return Err(anyhow!(
            "حجم فایل ({}) از سقف مجاز ۱۹۵۰ مگابایت تلگرام بیشتر است.",
            format_bytes_human(len)
        ));
    }

    let content_type = resp
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);

    let cd_name = resp
        .headers()
        .get(CONTENT_DISPOSITION)
        .and_then(|v| v.to_str().ok())
        .and_then(parse_content_disposition_filename);

    let url_name = reqwest::Url::parse(resp.url().as_str())
        .ok()
        .or_else(|| reqwest::Url::parse(fallback_url).ok())
        .and_then(|u| {
            u.path_segments()
                .and_then(|mut s| s.rfind(|seg| !seg.is_empty()))
                .map(percent_decode)
        })
        .filter(|s| !s.is_empty() && s != "download" && s != "uc" && s != "export");

    let ct_ext = content_type
        .as_deref()
        .and_then(ext_from_content_type)
        .or(forced_ext);

    let raw_name = cd_name
        .or(url_name)
        .unwrap_or_else(|| String::from("downloaded_file"));
    let safe_name = sanitize_filename(&raw_name, ct_ext);
    let dest_path = out_dir.join(&safe_name);

    let mut file = tokio::fs::File::create(&dest_path).await?;
    let mut written: u64 = 0;
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| anyhow!("قطع ارتباط هنگام دانلود فایل: {e}"))?
    {
        written = written.saturating_add(chunk.len() as u64);
        if written > max_bytes {
            let _ = file.flush().await;
            drop(file);
            let _ = tokio::fs::remove_file(&dest_path).await;
            return Err(anyhow!(
                "حجم فایل از سقف مجاز ۱۹۵۰ مگابایت تلگرام بیشتر است."
            ));
        }
        file.write_all(&chunk).await?;
    }
    file.flush().await?;
    if written == 0 {
        let _ = tokio::fs::remove_file(&dest_path).await;
        return Err(anyhow!("فایل دانلودشده خالی بود."));
    }

    Ok(DownloadedItem {
        file_path: dest_path,
        display_title: safe_name,
        performer: String::new(),
        duration_secs: 0,
        thumb_url: None,
        content_type,
    })
}

async fn download_google_drive(
    http: &reqwest::Client,
    file_id: &str,
    out_dir: &Path,
    max_bytes: u64,
) -> Result<DownloadedItem> {
    let initial_url = format!(
        "https://drive.usercontent.google.com/download?id={file_id}&export=download&confirm=t"
    );
    let resp = tokio::time::timeout(
        Duration::from_secs(30),
        http.get(&initial_url)
            .header(USER_AGENT, BROWSER_USER_AGENT)
            .send(),
    )
    .await
    .map_err(|_| anyhow!("اتصال به گوگل‌درایو زمان‌بر شد."))?
    .map_err(|e| anyhow!("خطا در اتصال به گوگل‌درایو: {e}"))?;

    let is_html = resp
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| ct.to_ascii_lowercase().contains("text/html"));

    if !is_html {
        return stream_response_to_dir(resp, out_dir, &initial_url, None, max_bytes).await;
    }

    let cookie = collect_cookie_header(&resp);
    let html = read_bounded_html(resp).await;
    let Some(confirm_url) = parse_gdrive_confirm_url(&html, file_id) else {
        return Err(anyhow!("{}", classify_gdrive_html_error(&html)));
    };
    validate_public_url(&confirm_url).await?;

    let mut req = http
        .get(&confirm_url)
        .header(USER_AGENT, BROWSER_USER_AGENT);
    if let Some(c) = cookie {
        req = req.header(COOKIE, c);
    }
    let resp2 = tokio::time::timeout(Duration::from_secs(30), req.send())
        .await
        .map_err(|_| anyhow!("تایید دانلود فایل حجیم از گوگل‌درایو زمان‌بر شد."))?
        .map_err(|e| anyhow!("خطا در دریافت فایل از گوگل‌درایو: {e}"))?;

    let still_html = resp2
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| ct.to_ascii_lowercase().contains("text/html"));

    if still_html {
        let html2 = read_bounded_html(resp2).await;
        return Err(anyhow!("{}", classify_gdrive_html_error(&html2)));
    }

    stream_response_to_dir(resp2, out_dir, &confirm_url, None, max_bytes).await
}

async fn download_mediafire(
    http: &reqwest::Client,
    page_url: &str,
    out_dir: &Path,
    max_bytes: u64,
) -> Result<DownloadedItem> {
    let resp = tokio::time::timeout(
        Duration::from_secs(25),
        http.get(page_url)
            .header(USER_AGENT, BROWSER_USER_AGENT)
            .send(),
    )
    .await
    .map_err(|_| anyhow!("اتصال به مدیافایر زمان‌بر شد."))?
    .map_err(|e| anyhow!("خطا در اتصال به مدیافایر: {e}"))?;

    let is_html = resp
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| ct.to_ascii_lowercase().contains("text/html"));

    if !is_html {
        return stream_response_to_dir(resp, out_dir, page_url, None, max_bytes).await;
    }

    let html = read_bounded_html(resp).await;
    let direct_url = MEDIAFIRE_DIRECT_RE
        .find(&html)
        .map(|m| m.as_str().to_string())
        .ok_or_else(|| anyhow!("لینک دانلود مستقیم در صفحه مدیافایر پیدا نشد (ممکن است فایل حذف شده باشد)."))?;
    validate_public_url(&direct_url).await?;

    let dl_resp = tokio::time::timeout(
        Duration::from_secs(30),
        http.get(&direct_url)
            .header(USER_AGENT, BROWSER_USER_AGENT)
            .send(),
    )
    .await
    .map_err(|_| anyhow!("دانلود از سرور مدیافایر زمان‌بر شد."))?
    .map_err(|e| anyhow!("خطا در دانلود از مدیافایر: {e}"))?;

    stream_response_to_dir(dl_resp, out_dir, &direct_url, None, max_bytes).await
}

async fn download_http_direct(
    http: &reqwest::Client,
    url: &str,
    out_dir: &Path,
    forced_ext: Option<&str>,
    max_bytes: u64,
    reject_html: bool,
) -> Result<DownloadedItem> {
    let resp = tokio::time::timeout(
        Duration::from_secs(30),
        http.get(url)
            .header(USER_AGENT, BROWSER_USER_AGENT)
            .send(),
    )
    .await
    .map_err(|_| anyhow!("اتصال به لینک دانلود زمان‌بر شد."))?
    .map_err(|e| anyhow!("خطا در اتصال به لینک: {e}"))?;

    let is_html = resp
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| ct.to_ascii_lowercase().contains("text/html"));
    if reject_html && is_html {
        return Err(anyhow!("HTML_PAGE"));
    }

    stream_response_to_dir(resp, out_dir, url, forced_ext, max_bytes).await
}

async fn ytdlp_download_universal(
    url: &str,
    out_dir: &Path,
    mode: DownloadMode,
) -> Result<DownloadedItem> {
    let out_tmpl = out_dir.join("media.%(ext)s");
    let mut cmd = Command::new("yt-dlp");
    cmd.args([
        "--quiet",
        "--no-warnings",
        "--socket-timeout",
        "20",
        "--no-playlist",
        "--max-filesize",
        "1950M",
        "--print-json",
    ]);

    match mode {
        DownloadMode::Audio => {
            cmd.args(["--format", "bestaudio/best"]);
        }
        DownloadMode::Video | DownloadMode::Auto | DownloadMode::Document => {
            let fmt = "bestvideo[height<=1080][vcodec^=avc]+bestaudio[ext=m4a]/bestvideo[height<=1080][ext=mp4]+bestaudio[ext=m4a]/bestvideo[height<=1080]+bestaudio/best[height<=1080]/bv*+ba/b";
            cmd.args(["--format", fmt, "--merge-output-format", "mp4"]);
        }
    }

    cmd.arg("-o")
        .arg(&out_tmpl)
        .arg(url)
        .kill_on_drop(true);

    let output = tokio::time::timeout(Duration::from_secs(300), cmd.output())
        .await
        .map_err(|_| anyhow!("زمان دانلود رسانه تمام شد (بیش از ۵ دقیقه)."))?
        .map_err(|e| anyhow!("خطا در اجرای موتور دانلود: {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let low = stderr.to_ascii_lowercase();
        if low.contains("file is larger than max-filesize") {
            return Err(anyhow!(
                "حجم این فایل بیشتر از سقف مجاز ۱۹۵۰ مگابایت تلگرام است."
            ));
        }
        if low.contains("login required") || low.contains("sign in") || low.contains("private") {
            return Err(anyhow!(
                "این محتوا خصوصی است یا نیاز به ورود به حساب کاربری دارد."
            ));
        }
        return Err(anyhow!(
            "امکان دانلود از این لینک وجود نداشت: {}",
            stderr.lines().last().unwrap_or("خطای ناشناخته").trim()
        ));
    }

    let stdout_str = String::from_utf8_lossy(&output.stdout);
    let json_line = stdout_str
        .lines()
        .rev()
        .find(|line| line.trim_start().starts_with('{'))
        .unwrap_or("{}");
    let info: Value = serde_json::from_str(json_line).unwrap_or(Value::Object(Default::default()));

    let mut file_path = info
        .get("requested_downloads")
        .and_then(Value::as_array)
        .and_then(|arr| arr.first())
        .and_then(|item| item.get("filepath"))
        .and_then(Value::as_str)
        .or_else(|| info.get("_filename").and_then(Value::as_str))
        .map(PathBuf::from)
        .filter(|p| p.exists());

    if file_path.is_none() {
        let mut rd = tokio::fs::read_dir(out_dir).await?;
        while let Ok(Some(entry)) = rd.next_entry().await {
            let p = entry.path();
            if p.is_file()
                && let Some(name) = p.file_name().and_then(|n| n.to_str())
                && !name.ends_with(".part")
                && !name.ends_with(".ytdl")
            {
                file_path = Some(p);
                break;
            }
        }
    }

    let raw_path = file_path.ok_or_else(|| anyhow!("فایل دانلودشده روی دیسک پیدا نشد."))?;

    let title = info
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("رسانه دانلودی")
        .to_string();
    let performer = info
        .get("uploader")
        .or_else(|| info.get("channel"))
        .or_else(|| info.get("artist"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("")
        .to_string();
    let duration_secs = info
        .get("duration")
        .and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f as i64)))
        .unwrap_or(0);
    let thumb_url = info
        .get("thumbnail")
        .and_then(Value::as_str)
        .filter(|s| s.starts_with("http"))
        .map(str::to_string);

    // Rename to a clean human-readable filename inside out_dir so Telegram displays it nicely.
    let ext = raw_path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    let pretty_name = sanitize_filename(&title, ext.as_deref());
    let pretty_path = out_dir.join(&pretty_name);
    let final_path = if pretty_path != raw_path && tokio::fs::rename(&raw_path, &pretty_path).await.is_ok() {
        pretty_path
    } else {
        raw_path
    };

    Ok(DownloadedItem {
        file_path: final_path,
        display_title: title,
        performer,
        duration_secs,
        thumb_url,
        content_type: None,
    })
}

async fn extract_video_thumbnail(video_path: &Path, thumb_path: &Path, duration_secs: i64) -> bool {
    let seek_s = if duration_secs > 6 {
        (duration_secs / 3).min(10)
    } else {
        0
    };
    let seek_str = seek_s.to_string();
    let status = tokio::time::timeout(
        Duration::from_secs(20),
        Command::new("ffmpeg")
            .args(["-v", "error", "-y", "-ss", &seek_str, "-i"])
            .arg(video_path)
            .args(["-vf", "scale=320:-2", "-frames:v", "1", "-q:v", "4"])
            .arg(thumb_path)
            .status(),
    )
    .await;
    matches!(status, Ok(Ok(s)) if s.success())
        && tokio::fs::metadata(thumb_path)
            .await
            .is_ok_and(|m| m.len() > 512)
}

fn detect_media_kind(
    path: &Path,
    content_type: Option<&str>,
    mode: DownloadMode,
    file_size: u64,
) -> DetectedMediaKind {
    if mode == DownloadMode::Document {
        return DetectedMediaKind::Document;
    }
    if mode == DownloadMode::Audio {
        return DetectedMediaKind::Audio;
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    let mime = content_type
        .unwrap_or("")
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();

    if mode == DownloadMode::Video || is_video_ext(&ext) || mime.starts_with("video/") {
        return DetectedMediaKind::Video;
    }
    if is_audio_ext(&ext) || mime.starts_with("audio/") {
        return DetectedMediaKind::Audio;
    }
    if ext == "gif" || mime == "image/gif" {
        return DetectedMediaKind::Animation;
    }
    if (is_photo_ext(&ext) || mime.starts_with("image/")) && mime != "image/svg+xml" {
        if file_size <= TELEGRAM_MAX_PHOTO_BYTES {
            return DetectedMediaKind::Photo;
        }
        return DetectedMediaKind::Document;
    }
    DetectedMediaKind::Document
}

async fn download_by_kind(
    http: &reqwest::Client,
    raw_url: &str,
    kind: &LinkKind,
    mode: DownloadMode,
    out_dir: &Path,
) -> Result<DownloadedItem> {
    let max_bytes = cinema::TELEGRAM_MAX_UPLOAD_BYTES;
    match kind {
        LinkKind::GoogleDrive { file_id } => {
            download_google_drive(http, file_id, out_dir, max_bytes).await
        }
        LinkKind::GoogleDocs { ext, .. } => {
            let export_url = rewrite_cloud_url(raw_url, kind);
            validate_public_url(&export_url).await?;
            download_http_direct(http, &export_url, out_dir, Some(ext), max_bytes, true)
                .await
                .map_err(|_| {
                    anyhow!(
                        "دانلود این سند گوگل ناموفق بود؛ مطمئن شوید دسترسی لینک عمومی (Anyone with the link) است."
                    )
                })
        }
        LinkKind::Dropbox | LinkKind::GitHubBlob | LinkKind::OneDrive => {
            let direct = rewrite_cloud_url(raw_url, kind);
            validate_public_url(&direct).await?;
            match download_http_direct(http, &direct, out_dir, None, max_bytes, true).await {
                Ok(item) => Ok(item),
                Err(_) => ytdlp_download_universal(raw_url, out_dir, mode).await,
            }
        }
        LinkKind::MediaFire => download_mediafire(http, raw_url, out_dir, max_bytes).await,
        LinkKind::YouTube { .. }
        | LinkKind::AudioPlatform { .. }
        | LinkKind::SocialMedia { .. } => ytdlp_download_universal(raw_url, out_dir, mode).await,
        LinkKind::DirectFile => {
            match download_http_direct(http, raw_url, out_dir, None, max_bytes, true).await {
                Ok(item) => Ok(item),
                Err(_) => ytdlp_download_universal(raw_url, out_dir, mode).await,
            }
        }
        LinkKind::Unknown => {
            // Try direct HTTP first (rejecting HTML pages); if it's an HTML webpage, fall back to yt-dlp!
            match download_http_direct(http, raw_url, out_dir, None, max_bytes, true).await {
                Ok(item) => Ok(item),
                Err(err) if err.to_string() == "HTML_PAGE" => {
                    ytdlp_download_universal(raw_url, out_dir, mode).await
                }
                Err(direct_err) => match ytdlp_download_universal(raw_url, out_dir, mode).await {
                    Ok(item) => Ok(item),
                    Err(_) => Err(direct_err),
                },
            }
        }
    }
}

/// Universal download-and-send pipeline: supports Google Drive, Google Docs, Dropbox, MediaFire,
/// GitHub, OneDrive, YouTube, Instagram, TikTok, X, SoundCloud, Aparat, and any direct file URL.
/// Integrates with Telegram archive channel caching (`CINEMA_CACHE_CHAT_ID`) and singleflight deduplication.
pub async fn deliver_universal_url(
    state: &Arc<AppState>,
    chat_id: i64,
    reply: ReplyTarget,
    raw_url: String,
    mode: DownloadMode,
    fallback_rows: Option<&[Vec<Btn>]>,
) {
    let url = raw_url.trim().to_string();
    if let Err(err) = validate_public_url(&url).await {
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!(
                "<h4>{} لینک غیرمجاز یا نامعتبر</h4><p>{}</p>",
                tag(emoji::WARN),
                escape_html(&err.to_string()),
            ),
            None,
        )
        .await;
        return;
    }

    let kind = classify_url(&url);
    let cache_key = normalize_universal_cache_key(&url, mode);

    // 1) Fast path: instant Telegram cache copy (< 1s, zero bandwidth/CPU).
    if let Ok(Some(cached)) = state.db.get_media_cache(&cache_key).await {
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
        let _ = state.db.delete_media_cache(&cache_key).await;
    }

    let mode_label = match mode {
        DownloadMode::Video => "ویدیو",
        DownloadMode::Audio => "فایل صوتی",
        DownloadMode::Document => "فایل اصلی",
        DownloadMode::Auto => "خودکار",
    };
    let status_html = format!(
        "<h4>{} در حال دانلود از {}…</h4><p>حالت دریافت: <b>{}</b><br/>پس از تکمیل دانلود، فایل مستقیم در تلگرام ارسال می‌شود.</p>",
        tag(emoji::INBOX),
        escape_html(kind.label_fa()),
        mode_label,
    );
    let Some(status_msg_id) = safe_reply_rich(state, chat_id, reply, status_html, None).await
    else {
        return;
    };

    let delivered_direct = Arc::new(AtomicBool::new(false));
    let delivered_flag = delivered_direct.clone();
    let st = state.clone();
    let ck = cache_key.clone();
    let url_clone = url.clone();
    let kind_clone = kind.clone();

    let res = state
        .coalesce_media_cache(&cache_key, || async move {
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
                    "فضای دیسک موقت سرور برای دانلود کافی نیست؛ لطفاً دقایقی دیگر تلاش کنید.",
                ));
            }

            let uid_part = &uuid::Uuid::new_v4().simple().to_string()[..10];
            let work_dir = st.config.downloads_dir.join(format!("udl_{uid_part}"));
            tokio::fs::create_dir_all(&work_dir)
                .await
                .map_err(|e| format!("خطا در ایجاد پوشه موقت دانلود: {e}"))?;
            let _cleanup = TempDirCleanup(work_dir.clone());

            let item = download_by_kind(&st.http, &url_clone, &kind_clone, mode, &work_dir)
                .await
                .map_err(|e| e.to_string())?;

            let raw_size = tokio::fs::metadata(&item.file_path)
                .await
                .map(|m| m.len())
                .unwrap_or(0);
            if raw_size == 0 {
                return Err(String::from("فایل دانلودشده خالی یا خراب بود."));
            }
            if raw_size > cinema::TELEGRAM_MAX_UPLOAD_BYTES {
                return Err(format!(
                    "حجم فایل ({}) بیشتر از سقف مجاز ۱۹۵۰ مگابایت تلگرام است.",
                    format_bytes_human(raw_size)
                ));
            }

            let media_kind = detect_media_kind(
                &item.file_path,
                item.content_type.as_deref(),
                mode,
                raw_size,
            );

            let (final_path, width, height, dur_secs) = match media_kind {
                DetectedMediaKind::Video => {
                    let (fp, _) = remux_to_mp4_if_needed(item.file_path).await;
                    let (w, h, pd) = probe_video_geometry(&fp).await;
                    let dur = if pd > 0 { pd } else { item.duration_secs };
                    (fp, w, h, dur)
                }
                DetectedMediaKind::Audio => {
                    let is_flac = item
                        .file_path
                        .extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case("flac"));
                    let fp = if is_flac {
                        item.file_path
                    } else {
                        ensure_uploadable_audio_path(item.file_path).await.0
                    };
                    let pd = media::get_media_duration(&fp).await.round() as i64;
                    let dur = if pd > 0 { pd } else { item.duration_secs };
                    (fp, 0, 0, dur)
                }
                _ => (item.file_path, 0, 0, 0),
            };

            let final_size = tokio::fs::metadata(&final_path)
                .await
                .map(|m| m.len())
                .unwrap_or(0);
            if final_size == 0 {
                return Err(String::from("فایل نهایی خالی بود."));
            }
            if final_size > cinema::TELEGRAM_MAX_UPLOAD_BYTES {
                return Err(format!(
                    "حجم فایل نهایی ({}) بالاتر از سقف مجاز ۱۹۵۰ مگابایت تلگرام است.",
                    format_bytes_human(final_size)
                ));
            }

            let thumb_path = work_dir.join("thumb.jpg");
            let mut thumb_uploaded =
                upload_optional_thumb(&st, item.thumb_url.as_deref(), &thumb_path).await;
            if thumb_uploaded.is_none()
                && media_kind == DetectedMediaKind::Video
                && extract_video_thumbnail(&final_path, &thumb_path, dur_secs).await
            {
                thumb_uploaded = st.bot.upload_file(&thumb_path).await.ok();
            }

            let title_final = if !item.display_title.trim().is_empty() {
                item.display_title.clone()
            } else {
                final_path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("فایل دانلودی")
                    .to_string()
            };
            let performer_final = if !item.performer.trim().is_empty() {
                item.performer.clone()
            } else {
                kind_clone.label_fa().to_string()
            };

            let mut uploaded = st
                .bot
                .upload_file(&final_path)
                .await
                .map_err(|e| format!("خطا در آپلود فایل به تلگرام: {e}"))?;

            let media_payload = match media_kind {
                DetectedMediaKind::Video => {
                    uploaded = uploaded
                        .duration(dur_secs.max(0) as f64)
                        .dimensions(width, height);
                    uploaded.as_auto_media_with_thumbnail(thumb_uploaded.as_ref())
                }
                DetectedMediaKind::Audio => {
                    uploaded = uploaded
                        .duration(dur_secs.max(0) as f64)
                        .title(title_final.clone())
                        .performer(performer_final.clone());
                    uploaded.as_auto_media_with_thumbnail(thumb_uploaded.as_ref())
                }
                DetectedMediaKind::Photo | DetectedMediaKind::Animation => {
                    uploaded.as_auto_media()
                }
                DetectedMediaKind::Document => uploaded.as_document_media(),
            };

            let size_str = format_bytes_human(final_size);
            let head_icon: TgIcon = match media_kind {
                DetectedMediaKind::Video => emoji::VIDEO,
                DetectedMediaKind::Audio => emoji::MUSIC,
                DetectedMediaKind::Photo | DetectedMediaKind::Animation => emoji::PHOTO,
                DetectedMediaKind::Document => emoji::PACKAGE,
            };

            let caption = match media_kind {
                DetectedMediaKind::Video => {
                    let dur_part = if dur_secs > 0 {
                        format!("{} <code>{}</code> • ", tag(emoji::CLOCK), format_hhmmss(dur_secs))
                    } else {
                        String::new()
                    };
                    format!(
                        "{} <b>{}</b>\n{}{} <code>{}</code> • {} <i>{}</i>",
                        tag(head_icon),
                        escape_html(&title_final),
                        dur_part,
                        tag(emoji::PACKAGE),
                        size_str,
                        tag(emoji::CLOUD),
                        escape_html(kind_clone.label_fa()),
                    )
                }
                DetectedMediaKind::Audio => {
                    let dur_part = if dur_secs > 0 {
                        format!(" • {} <code>{}</code>", tag(emoji::CLOCK), format_hhmmss(dur_secs))
                    } else {
                        String::new()
                    };
                    format!(
                        "{} <b>{}</b>\n{} <code>{}</code>{}\n{} <code>{}</code> • {} <i>{}</i>",
                        tag(head_icon),
                        escape_html(&title_final),
                        tag(emoji::USER),
                        escape_html(&performer_final),
                        dur_part,
                        tag(emoji::PACKAGE),
                        size_str,
                        tag(emoji::CLOUD),
                        escape_html(kind_clone.label_fa()),
                    )
                }
                _ => format!(
                    "{} <b>{}</b>\n{} حجم: <code>{}</code> • {} <i>{}</i>",
                    tag(head_icon),
                    escape_html(&title_final),
                    tag(emoji::PACKAGE),
                    size_str,
                    tag(emoji::CLOUD),
                    escape_html(kind_clone.label_fa()),
                ),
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
                source: kind_clone.source_tag().to_string(),
                is_video: media_kind == DetectedMediaKind::Video,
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
                thumb_url: item.thumb_url,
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
                let _ = state.db.delete_media_cache(&cache_key).await;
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
                    "<h4>{} دانلود لینک ناموفق بود</h4><p>{}</p>",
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
    fn classifies_all_major_link_types() {
        assert_eq!(
            classify_url("https://drive.google.com/file/d/1AbCdEfGhIjKlMnOpQrStUvWxYz/view?usp=sharing"),
            LinkKind::GoogleDrive {
                file_id: "1AbCdEfGhIjKlMnOpQrStUvWxYz".into()
            }
        );
        assert_eq!(
            classify_url("https://drive.google.com/open?id=1AbCdEfGhIjKlMnOpQrStUvWxYz"),
            LinkKind::GoogleDrive {
                file_id: "1AbCdEfGhIjKlMnOpQrStUvWxYz".into()
            }
        );
        assert!(matches!(
            classify_url("https://docs.google.com/spreadsheets/d/1AbCdEfGhIjKlMnOpQrSt/edit#gid=0"),
            LinkKind::GoogleDocs {
                doc_type: "spreadsheets",
                ext: "xlsx",
                ..
            }
        ));
        assert_eq!(
            classify_url("https://www.dropbox.com/s/abc123/test.zip?dl=0"),
            LinkKind::Dropbox
        );
        assert_eq!(
            classify_url("https://www.mediafire.com/file/xyz123/archive.rar/file"),
            LinkKind::MediaFire
        );
        assert_eq!(
            classify_url("https://github.com/rust-lang/rust/blob/master/README.md"),
            LinkKind::GitHubBlob
        );
        assert!(matches!(
            classify_url("https://www.instagram.com/reel/Cxyz12345/"),
            LinkKind::SocialMedia {
                label: "اینستاگرام"
            }
        ));
        assert!(matches!(
            classify_url("https://vt.tiktok.com/ZS2abc/"),
            LinkKind::SocialMedia {
                label: "تیک‌تاک"
            }
        ));
        assert!(matches!(
            classify_url("https://x.com/user/status/123456789"),
            LinkKind::SocialMedia {
                label: "ایکس (توییتر)"
            }
        ));
        assert!(matches!(
            classify_url("https://soundcloud.com/artist/track"),
            LinkKind::AudioPlatform {
                label: "ساندکلود"
            }
        ));
        assert_eq!(
            classify_url("https://cdn.example.com/files/manual.pdf"),
            LinkKind::DirectFile
        );
    }

    #[test]
    fn rewrites_cloud_links_cleanly() {
        let db = rewrite_cloud_url(
            "https://www.dropbox.com/s/abc/book.pdf?dl=0&rlkey=xyz",
            &LinkKind::Dropbox,
        );
        assert!(db.contains("dl=1"));
        assert!(!db.contains("dl=0"));

        let gh = rewrite_cloud_url(
            "https://github.com/org/repo/blob/main/docs/guide.pdf",
            &LinkKind::GitHubBlob,
        );
        assert_eq!(gh, "https://raw.githubusercontent.com/org/repo/main/docs/guide.pdf");

        let gd = rewrite_cloud_url(
            "https://docs.google.com/document/d/1AbCdEfGhIjKlMnOpQrSt/edit",
            &LinkKind::GoogleDocs {
                doc_type: "document",
                file_id: "1AbCdEfGhIjKlMnOpQrSt".into(),
                export_fmt: "pdf",
                ext: "pdf",
            },
        );
        assert_eq!(
            gd,
            "https://docs.google.com/document/d/1AbCdEfGhIjKlMnOpQrSt/export?format=pdf"
        );
    }

    #[test]
    fn parses_content_disposition_utf8_and_ascii_filenames() {
        assert_eq!(
            parse_content_disposition_filename(
                "attachment; filename=\"fallback.pdf\"; filename*=UTF-8''%DA%A9%D8%AA%D8%A7%D8%A8.pdf"
            )
            .as_deref(),
            Some("کتاب.pdf")
        );
        assert_eq!(
            parse_content_disposition_filename("attachment; filename=\"my_archive.zip\"").as_deref(),
            Some("my_archive.zip")
        );
        assert_eq!(
            sanitize_filename("../evil/file:name?.pdf", None),
            "file_name_.pdf"
        );
    }

    #[test]
    fn parses_gdrive_virus_scan_confirmation_form() {
        let html = r#"
            <form id="download-form" action="https://drive.usercontent.google.com/download" method="get">
              <input type="hidden" name="id" value="1AbCdEfGhIjKlMnOpQrSt">
              <input type="hidden" name="export" value="download">
              <input type="hidden" name="confirm" value="t">
              <input type="hidden" name="uuid" value="550e8400-e29b-41d4-a716-446655440000">
            </form>
        "#;
        let url = parse_gdrive_confirm_url(html, "1AbCdEfGhIjKlMnOpQrSt").unwrap();
        assert!(url.starts_with("https://drive.usercontent.google.com/download?"));
        assert!(url.contains("id=1AbCdEfGhIjKlMnOpQrSt"));
        assert!(url.contains("confirm=t"));
        assert!(url.contains("uuid=550e8400-e29b-41d4-a716-446655440000"));
    }

    #[test]
    fn extracts_mode_and_url_from_commands() {
        assert_eq!(
            parse_mode_and_url("صوت https://youtu.be/dQw4w9WgXcQ"),
            Some((
                Some(DownloadMode::Audio),
                "https://youtu.be/dQw4w9WgXcQ".into()
            ))
        );
        assert_eq!(
            parse_mode_and_url("فایل https://drive.google.com/file/d/1234567890ab/view)."),
            Some((
                Some(DownloadMode::Document),
                "https://drive.google.com/file/d/1234567890ab/view".into()
            ))
        );
        assert_eq!(
            parse_mode_and_url("https://example.com/a.zip"),
            Some((None, "https://example.com/a.zip".into()))
        );
    }

    #[test]
    fn gdrive_cache_keys_normalize_across_url_variants() {
        let k1 = normalize_universal_cache_key(
            "https://drive.google.com/file/d/1AbCdEfGhIjKlMnOpQrSt/view?usp=sharing",
            DownloadMode::Auto,
        );
        let k2 = normalize_universal_cache_key(
            "https://drive.google.com/uc?id=1AbCdEfGhIjKlMnOpQrSt&export=download",
            DownloadMode::Auto,
        );
        assert_eq!(k1, k2);
        assert_eq!(k1, "gdrive:auto:1AbCdEfGhIjKlMnOpQrSt");
    }

    #[tokio::test]
    async fn blocks_private_and_loopback_ssrf_targets() {
        for bad in [
            "http://127.0.0.1/secret",
            "http://localhost:8080/admin",
            "http://169.254.169.254/latest/meta-data/",
            "http://10.0.0.1/internal",
            "http://192.168.1.1/router",
            "http://[::1]/local",
            "file:///etc/passwd",
        ] {
            assert!(
                validate_public_url(bad).await.is_err(),
                "expected SSRF block for {bad}"
            );
        }
    }

    #[tokio::test]
    async fn streams_direct_http_file_with_utf8_filename_and_enforces_size_cap() {
        use tokio::io::AsyncReadExt;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            for _ in 0..2 {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut req_buf = [0u8; 1024];
                let n = sock.read(&mut req_buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&req_buf[..n]);
                if req.starts_with("GET /big ") {
                    let body = vec![b'X'; 4096];
                    let head = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = sock.write_all(head.as_bytes()).await;
                    let _ = sock.write_all(&body).await;
                } else {
                    let body = b"%PDF-1.7 sample pdf content";
                    let head = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/pdf\r\nContent-Disposition: attachment; filename*=UTF-8''%DA%AF%D8%B2%D8%A7%D8%B1%D8%B4.pdf\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = sock.write_all(head.as_bytes()).await;
                    let _ = sock.write_all(body).await;
                }
            }
        });

        let http = reqwest::Client::new();
        let tmp_dir = std::env::temp_dir().join(format!("udl_test_{}", uuid::Uuid::new_v4().simple()));
        tokio::fs::create_dir_all(&tmp_dir).await.unwrap();
        let _cleanup = TempDirCleanup(tmp_dir.clone());

        let ok_url = format!("http://{addr}/report");
        let item = download_http_direct(&http, &ok_url, &tmp_dir, None, 1024 * 1024, true)
            .await
            .unwrap();
        assert_eq!(item.display_title, "گزارش.pdf");
        assert!(item.file_path.exists());
        assert_eq!(
            detect_media_kind(&item.file_path, item.content_type.as_deref(), DownloadMode::Auto, 27),
            DetectedMediaKind::Document
        );

        let big_url = format!("http://{addr}/big");
        let err = download_http_direct(&http, &big_url, &tmp_dir, None, 1024, true)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("۱۹۵۰"));

        let _ = server.await;
    }
}
