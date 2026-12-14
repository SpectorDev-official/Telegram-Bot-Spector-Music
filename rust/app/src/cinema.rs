use std::cmp::Ordering;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use reqwest::header::{ACCEPT, CONTENT_LENGTH, CONTENT_RANGE, HeaderMap, HeaderValue, RANGE, USER_AGENT};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;
use tracing::{debug, info, warn};

pub const TELEGRAM_MAX_UPLOAD_BYTES: u64 = 1950 * 1024 * 1024;
pub const MIN_DISK_HEADROOM_BYTES: u64 = 2500 * 1024 * 1024;

use crate::db::CinemaPlaybackMeta;
use crate::state::AppState;
use crate::stream_proxy::StreamProxy;

const CINEMA_USER_AGENT: &str = "SpectorMediaPlayer/2.0";
const DETAIL_CACHE_TTL: Duration = Duration::from_secs(600);
const GENRE_CACHE_TTL: Duration = Duration::from_secs(1800);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CinemaGenre {
    pub id: i64,
    pub title: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CinemaSummary {
    pub id: i64,
    pub media_type: String, // "movie" | "serie"
    pub title: String,
    pub persian_title: String,
    pub year: Option<i64>,
    pub imdb: f64,
    pub rating: f64,
    pub duration_text: String,
    pub duration_secs: i64,
    pub classification: String,
    pub image: String,
    pub cover: String,
    pub genres: Vec<String>,
    pub countries: Vec<String>,
}

impl CinemaSummary {
    pub fn display_title(&self) -> String {
        let fa = self.persian_title.trim();
        let en = self.title.trim();
        match (fa.is_empty(), en.is_empty()) {
            (false, false) if !fa.eq_ignore_ascii_case(en) => format!("{fa} ({en})"),
            (false, _) => fa.to_string(),
            (true, false) => en.to_string(),
            (true, true) => format!("#{}", self.id),
        }
    }

    pub fn is_series(&self) -> bool {
        self.media_type == "serie" || self.media_type == "series"
    }

    pub fn poster_url(&self) -> Option<&str> {
        if !self.image.trim().is_empty() {
            Some(self.image.trim())
        } else if !self.cover.trim().is_empty() {
            Some(self.cover.trim())
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CinemaCastMember {
    pub name: String,
    pub role: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CinemaSourceLink {
    pub id: i64,
    pub quality: String,
    pub format_type: String,
    pub url: String,
    pub is_trailer: bool,
    pub is_dubbed: bool,
    pub resolution: i32,
    #[serde(default)]
    pub stream_sig: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CinemaEpisode {
    pub id: i64,
    pub title: String,
    pub description: String,
    pub duration_text: String,
    pub duration_secs: i64,
    pub links: Vec<CinemaSourceLink>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CinemaSeason {
    pub id: i64,
    pub title: String,
    pub episodes: Vec<CinemaEpisode>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CinemaDetail {
    pub summary: CinemaSummary,
    pub description: String,
    pub cast: Vec<CinemaCastMember>,
    pub links_enabled: bool,
    pub seasons_enabled: bool,
    pub sources: Vec<CinemaSourceLink>,
    pub trailer: Option<CinemaSourceLink>,
    pub seasons: Vec<CinemaSeason>,
}

impl CinemaDetail {
    pub fn cache_key(&self) -> String {
        detail_cache_key(&self.summary.media_type, self.summary.id)
    }

    pub fn hero_image_url(&self) -> Option<&str> {
        if !self.summary.cover.trim().is_empty() {
            Some(self.summary.cover.trim())
        } else if !self.summary.image.trim().is_empty() {
            Some(self.summary.image.trim())
        } else {
            None
        }
    }
}

#[derive(Debug, Clone)]
pub struct CachedCinemaDetail {
    pub detail: CinemaDetail,
    pub fetched_at: Instant,
}

#[derive(Debug, Clone)]
pub struct CinemaSearchCache {
    pub query_label: String,
    pub items: Vec<CinemaSummary>,
    pub requester: i64,
    pub chat_id: i64,
    pub trigger_msg_id: i32,
    pub thread_id: Option<i32>,
    pub index: usize,
    pub created_unix: f64,
    /// Optional header when opened from a browse/genre action.
    pub mode_tag: String,
    pub page: u32,
    pub sort_code: String,
    pub type_code: String,
    pub genre_id: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct CinemaStreamRequest {
    pub chat_id: i64,
    pub requester_id: i64,
    pub requester_mention: String,
    pub media_type: String,
    pub item_id: i64,
    pub season_idx: Option<usize>,
    pub episode_idx: Option<usize>,
    pub link_idx: usize,
    pub is_trailer: bool,
    pub resume_pos: Option<i64>,
    pub created_unix: f64,
}

pub fn detail_cache_key(media_type: &str, id: i64) -> String {
    let prefix = if media_type == "serie" || media_type == "series" {
        's'
    } else {
        'm'
    };
    format!("{prefix}{id}")
}

pub fn parse_detail_cache_key(key: &str) -> Option<(&'static str, i64)> {
    let first = key.chars().next()?;
    let id = key[first.len_utf8()..].parse::<i64>().ok()?;
    if id <= 0 {
        return None;
    }
    match first {
        's' => Some(("serie", id)),
        'm' => Some(("movie", id)),
        _ => None,
    }
}

pub fn bookmark_key(
    media_type: &str,
    item_id: i64,
    season_idx: Option<usize>,
    episode_idx: Option<usize>,
) -> String {
    let prefix = if media_type == "serie" || media_type == "series" {
        's'
    } else {
        'm'
    };
    match (season_idx, episode_idx) {
        (Some(s), Some(e)) => format!("{prefix}:{item_id}:{s}:{e}"),
        _ => format!("{prefix}:{item_id}"),
    }
}

pub fn bookmark_key_from_meta(meta: &CinemaPlaybackMeta) -> String {
    bookmark_key(
        &meta.media_type,
        meta.item_id,
        meta.season_idx,
        meta.episode_idx,
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClientAuthMode {
    DirectMovra,
    Relay,
    Disabled,
}

pub fn active_backend_mode(state: &AppState) -> ClientAuthMode {
    if !state.config.movra_api_url.trim().is_empty()
        && !state.config.movra_license_key.trim().is_empty()
    {
        return ClientAuthMode::DirectMovra;
    }
    if !state.config.cinema_relay_url.trim().is_empty() {
        return ClientAuthMode::Relay;
    }
    ClientAuthMode::Disabled
}

fn default_headers(extra_name: &str, extra_value: &str) -> Result<HeaderMap> {
    let mut headers = HeaderMap::new();
    headers.insert(USER_AGENT, HeaderValue::from_static(CINEMA_USER_AGENT));
    headers.insert(ACCEPT, HeaderValue::from_static("application/json"));
    if !extra_name.is_empty() && !extra_value.is_empty() {
        let k = reqwest::header::HeaderName::from_bytes(extra_name.as_bytes())?;
        let v = HeaderValue::from_str(extra_value)?;
        headers.insert(k, v);
    }
    Ok(headers)
}

fn decode_api_response(status: u16, raw_body: &str) -> Result<Value, (String, String)> {
    let parsed = serde_json::from_str::<Value>(raw_body);
    match parsed {
        Ok(val) => {
            if (200..300).contains(&status) {
                Ok(val)
            } else {
                let code = val
                    .get("code")
                    .and_then(|c| c.as_str())
                    .unwrap_or("")
                    .to_string();
                let raw_msg = val
                    .get("message")
                    .or_else(|| val.get("error"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                if !code.is_empty() || !raw_msg.is_empty() {
                    warn!(status, code = %code, msg = %raw_msg, "Cinema API error response");
                }
                Err((code, extract_api_error(&val, status)))
            }
        }
        Err(_) => {
            let low = raw_body.to_lowercase();
            let code = if low.contains("botguard") || low.contains("mfm_js") || low.contains("mfm-botguard") {
                String::from("botguard_challenge")
            } else {
                format!("http_{status}")
            };
            warn!(status, code = %code, "Cinema backend returned non-JSON HTML/challenge response");
            Err((
                code,
                String::from(
                    "سرویس فیلم و سریال موقتاً در دسترس نیست؛ لطفاً کمی بعد دوباره امتحان کنید.",
                ),
            ))
        }
    }
}

async fn ensure_relay_token(state: &AppState, force_refresh: bool) -> Result<String> {
    let relay_base = state.config.cinema_relay_url.trim_end_matches('/');
    if relay_base.is_empty() {
        return Err(anyhow!("بخش فیلم و سریال موقتاً غیرفعال است."));
    }

    if !force_refresh && let Some(tok) = state.cinema_relay_token.read().await.clone() {
        return Ok(tok);
    }

    let _guard = state.cinema_reg_lock.lock().await;
    if !force_refresh && let Some(tok) = state.cinema_relay_token.read().await.clone() {
        return Ok(tok);
    }

    let me = state
        .bot_user()
        .await
        .ok_or_else(|| anyhow!("اطلاعات ربات هنوز آماده نشده است؛ چند لحظه بعد امتحان کنید."))?;
    let bot_id = me.id;

    if !force_refresh
        && let Ok(Some(saved)) = state.db.get_relay_token(relay_base, bot_id).await
        && !saved.trim().is_empty()
    {
        *state.cinema_relay_token.write().await = Some(saved.clone());
        return Ok(saved);
    }

    let username = me
        .username
        .as_deref()
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("bot_{bot_id}"));
    let mut name = me.first_name.as_deref().unwrap_or("").trim().to_string();
    if name.is_empty() {
        name = username.clone();
    }

    let url = format!("{relay_base}/bots/register");
    let headers = default_headers("", "")?;
    let resp = state
        .http
        .post(&url)
        .timeout(REQUEST_TIMEOUT)
        .headers(headers)
        .json(&json!({
            "bot_id": bot_id,
            "bot_username": username,
            "bot_name": name,
        }))
        .send()
        .await
        .map_err(|e| {
            warn!("Cinema registration transport error: {e}");
            anyhow!("در حال حاضر ارتباط با سرویس سینما برقرار نشد؛ لطفاً کمی بعد دوباره تلاش کنید.")
        })?;

    let status = resp.status().as_u16();
    let raw_body = resp.text().await.unwrap_or_default();
    let payload = decode_api_response(status, &raw_body).map_err(|(_, msg)| anyhow!("{msg}"))?;

    let token = payload
        .get("bot_token")
        .or_else(|| payload.get("token"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            warn!("Cinema registration response missing token field");
            anyhow!("سرویس فیلم و سریال موقتاً در دسترس نیست؛ لطفاً کمی بعد دوباره امتحان کنید.")
        })?
        .to_string();

    if let Err(e) = state
        .db
        .save_relay_token(relay_base, bot_id, &username, &token)
        .await
    {
        warn!("Failed to persist Movra relay token to MongoDB: {e}");
    }
    *state.cinema_relay_token.write().await = Some(token.clone());
    info!(bot_id, username = %username, "Registered bot on Movra Cinema Relay");
    Ok(token)
}

async fn cinema_get_json(
    state: &AppState,
    path: &str,
    params: &[(&str, String)],
) -> Result<Value> {
    let mode = active_backend_mode(state);
    match mode {
        ClientAuthMode::Disabled => {
            Err(anyhow!("سرویس فیلم و سریال در تنظیمات سرور غیرفعال شده است."))
        }
        ClientAuthMode::DirectMovra => {
            let base = state.config.movra_api_url.trim_end_matches('/');
            let mapped = match path {
                "/browse" => {
                    let kind = params
                        .iter()
                        .find(|(k, _)| *k == "type")
                        .map(|(_, v)| v.as_str())
                        .unwrap_or("movies");
                    format!("/{kind}")
                }
                other => other.to_string(),
            };
            let filtered: Vec<(&str, String)> = if path == "/browse" {
                params
                    .iter()
                    .filter(|(k, _)| *k != "type")
                    .map(|(k, v)| (*k, v.clone()))
                    .collect()
            } else {
                params.to_vec()
            };
            let url = format!("{base}{mapped}");
            let headers = default_headers("X-License-Key", state.config.movra_license_key.trim())?;
            let resp = state
                .http
                .get(&url)
                .timeout(REQUEST_TIMEOUT)
                .headers(headers)
                .query(&filtered)
                .send()
                .await
                .map_err(|e| {
                    warn!("Cinema direct API transport error on {path}: {e}");
                    anyhow!("در حال حاضر ارتباط با سرویس سینما برقرار نشد؛ لطفاً کمی بعد دوباره تلاش کنید.")
                })?;
            let status = resp.status().as_u16();
            let raw_body = resp.text().await.unwrap_or_default();
            decode_api_response(status, &raw_body).map_err(|(_, msg)| anyhow!("{msg}"))
        }
        ClientAuthMode::Relay => {
            let base = state.config.cinema_relay_url.trim_end_matches('/');
            let url = format!("{base}{path}");
            for attempt in 0..2 {
                let token = ensure_relay_token(state, attempt > 0).await?;
                let headers = default_headers("Authorization", &format!("Bearer {token}"))?;
                let resp = state
                    .http
                    .get(&url)
                    .timeout(REQUEST_TIMEOUT)
                    .headers(headers)
                    .query(params)
                    .send()
                    .await
                    .map_err(|e| {
                        warn!("Cinema relay transport error on {path}: {e}");
                        anyhow!("در حال حاضر ارتباط با سرویس سینما برقرار نشد؛ لطفاً کمی بعد دوباره تلاش کنید.")
                    })?;
                let status = resp.status().as_u16();
                let raw_body = resp.text().await.unwrap_or_default();
                match decode_api_response(status, &raw_body) {
                    Ok(val) => return Ok(val),
                    Err((code, msg)) => {
                        if attempt == 0
                            && status == 401
                            && matches!(code.as_str(), "invalid_token" | "missing_token" | "")
                        {
                            *state.cinema_relay_token.write().await = None;
                            continue;
                        }
                        return Err(anyhow!("{msg}"));
                    }
                }
            }
            Err(anyhow!("در حال حاضر امکان دریافت اطلاعات وجود ندارد؛ لطفاً کمی بعد دوباره امتحان کنید."))
        }
    }
}

fn extract_api_error(val: &Value, _http_status: u16) -> String {
    let code = val.get("code").and_then(|v| v.as_str()).unwrap_or("");
    match code {
        "daily_limit_reached" => {
            String::from("ظرفیت جستجوی امروز این بخش تکمیل شده است؛ لطفاً فردا دوباره امتحان کنید.")
        }
        "rate_limited" => {
            String::from("درخواست‌های پیاپی زیاد بود؛ چند لحظه صبر کنید و دوباره تلاش کنید.")
        }
        "browse_page_capped" => {
            String::from("برای پیدا کردن عناوین بیشتر، نام فیلم یا سریال را مستقیم بنویسید.")
        }
        "query_too_short" | "invalid_type" | "validation_error" => {
            String::from("لطفاً نام فیلم یا سریال را دقیق‌تر (حداقل ۲ حرف) وارد کنید.")
        }
        "not_found" | "invalid_id" => String::from("عنوان موردنظر در آرشیو پیدا نشد."),
        _ => String::from("سرویس فیلم و سریال موقتاً در دسترس نیست؛ لطفاً کمی بعد دوباره امتحان کنید."),
    }
}

pub async fn search_cinema(
    state: &AppState,
    query: &str,
    media_type: Option<&str>,
    per_page: u32,
) -> Result<Vec<CinemaSummary>> {
    let clean = query.trim();
    if clean.chars().count() < 2 {
        return Err(anyhow!("عبارت جستجو باید حداقل ۲ کاراکتر باشد."));
    }
    let mut params = vec![
        ("q", clean.to_string()),
        ("per_page", per_page.clamp(1, 15).to_string()),
    ];
    if let Some(t) = media_type
        && matches!(t, "movie" | "serie")
    {
        params.push(("type", t.to_string()));
    }
    let val = cinema_get_json(state, "/search", &params).await?;
    Ok(parse_summary_list(&val))
}

pub async fn browse_cinema(
    state: &AppState,
    list_type: &str, // "movies" | "series"
    sort: &str,      // "id_desc" | "imdb_desc" | "year_desc" | "rating_desc"
    page: u32,
    genre_id: Option<i64>,
) -> Result<Vec<CinemaSummary>> {
    let mut params = vec![
        ("type", list_type.to_string()),
        ("sort", sort.to_string()),
        ("page", page.clamp(1, 3).to_string()),
        ("per_page", String::from("12")),
    ];
    if let Some(gid) = genre_id
        && gid > 0
    {
        params.push(("genre", gid.to_string()));
    }
    let val = cinema_get_json(state, "/browse", &params).await?;
    Ok(parse_summary_list(&val))
}

pub async fn fetch_genres(state: &AppState) -> Result<Vec<CinemaGenre>> {
    {
        let cache = state.cinema_genres_cache.read().await;
        if let Some((ts, ref list)) = *cache
            && ts.elapsed() < GENRE_CACHE_TTL
        {
            return Ok(list.clone());
        }
    }

    let val = cinema_get_json(state, "/genres", &[]).await?;
    let mut list = Vec::new();
    if let Some(arr) = val.get("data").and_then(|d| d.as_array()) {
        for item in arr {
            let id = json_i64(item.get("id"));
            let title = item
                .get("title")
                .or_else(|| item.get("name"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            if id > 0 && !title.is_empty() {
                list.push(CinemaGenre { id, title });
            }
        }
    }
    *state.cinema_genres_cache.write().await = Some((Instant::now(), list.clone()));
    Ok(list)
}

pub async fn fetch_detail(
    state: &AppState,
    media_type: &str,
    id: i64,
    quality_pref: &str,
) -> Result<CinemaDetail> {
    let key = detail_cache_key(media_type, id);
    {
        let cache = state.cinema_detail_cache.read().await;
        if let Some(entry) = cache.get(&key)
            && entry.fetched_at.elapsed() < DETAIL_CACHE_TTL
        {
            let mut detail = entry.detail.clone();
            reorder_detail_links(&mut detail, quality_pref);
            return Ok(detail);
        }
    }

    let endpoint = if media_type == "serie" || media_type == "series" {
        format!("/series/{id}")
    } else {
        format!("/movies/{id}")
    };
    let val = cinema_get_json(state, &endpoint, &[]).await?;
    let data = val
        .get("data")
        .filter(|d| d.is_object())
        .ok_or_else(|| anyhow!("اطلاعات این عنوان در سرور پیدا نشد."))?;

    let mut detail = parse_detail_value(data, media_type)?;
    reorder_detail_links(&mut detail, quality_pref);
    cache_detail_stream_sigs(state, &detail).await;

    {
        let mut cache = state.cinema_detail_cache.write().await;
        if cache.len() >= 120 {
            cache.clear();
        }
        cache.insert(
            key,
            CachedCinemaDetail {
                detail: detail.clone(),
                fetched_at: Instant::now(),
            },
        );
    }
    Ok(detail)
}

async fn cache_detail_stream_sigs(state: &AppState, detail: &CinemaDetail) {
    let mut map = state.cinema_stream_sigs.write().await;
    if map.len() >= 512 {
        map.clear();
    }
    if let Some(ref tr) = detail.trailer
        && !tr.stream_sig.is_empty()
    {
        map.insert(tr.url.clone(), tr.stream_sig.clone());
    }
    for src in &detail.sources {
        if !src.stream_sig.is_empty() {
            map.insert(src.url.clone(), src.stream_sig.clone());
        }
    }
    for s in &detail.seasons {
        for ep in &s.episodes {
            for link in &ep.links {
                if !link.stream_sig.is_empty() {
                    map.insert(link.url.clone(), link.stream_sig.clone());
                }
            }
        }
    }
}

pub async fn prepare_cinema_playback_url(
    state: &Arc<AppState>,
    source_url: &str,
    explicit_sig: Option<&str>,
) -> String {
    let clean = source_url.trim();
    if !clean.starts_with("http://") && !clean.starts_with("https://") {
        return clean.to_string();
    }
    // Already running through local loopback stream proxy
    if clean.starts_with("http://127.0.0.1:") {
        return clean.to_string();
    }

    let sig = match explicit_sig.map(str::trim).filter(|s| !s.is_empty()) {
        Some(s) => s.to_string(),
        None => state
            .cinema_stream_sigs
            .read()
            .await
            .get(clean)
            .cloned()
            .unwrap_or_default(),
    };

    if sig.is_empty() || active_backend_mode(state) != ClientAuthMode::Relay {
        return clean.to_string();
    }

    let mode = std::env::var("CINEMA_STREAM_MODE")
        .unwrap_or_else(|_| String::from("auto"))
        .trim()
        .to_ascii_lowercase();
    if mode == "direct" {
        return clean.to_string();
    }
    if mode != "relay" && is_direct_media_reachable(state, clean).await {
        return clean.to_string();
    }

    let relay_base = state.config.cinema_relay_url.trim_end_matches('/');
    let relay_stream_url = format!(
        "{relay_base}/stream?u={}&sig={}",
        percent_encode_component(clean),
        percent_encode_component(&sig),
    );
    let proxy = match state
        .stream_proxy
        .get_or_try_init(|| StreamProxy::start(state.http.clone()))
        .await
    {
        Ok(p) => p,
        Err(e) => {
            warn!("Failed to start local cinema stream proxy: {e}");
            return clean.to_string();
        }
    };

    let st_get = Arc::clone(state);
    let st_ref = Arc::clone(state);
    let local_url = proxy
        .register_target(
            relay_stream_url,
            true,
            clean,
            move || {
                let st = Arc::clone(&st_get);
                Box::pin(async move { ensure_relay_token(&st, false).await.ok() })
            },
            move || {
                let st = Arc::clone(&st_ref);
                Box::pin(async move { ensure_relay_token(&st, true).await.ok() })
            },
        )
        .await;
    debug!(upstream = clean, local = %local_url, "Routed cinema stream via Movra relay chunk proxy");
    local_url
}

async fn is_direct_media_reachable(state: &AppState, url: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(url) else {
        return false;
    };
    let Some(host) = parsed.host_str().map(str::to_ascii_lowercase) else {
        return false;
    };
    let port = parsed.port_or_known_default().unwrap_or(80);
    let cache_key = format!("{host}:{port}");
    {
        let cache = state.direct_host_reach_cache.read().await;
        if let Some((ts, ok)) = cache.get(&cache_key)
            && ts.elapsed() < Duration::from_secs(600)
        {
            return *ok;
        }
    }

    let ok = tokio::time::timeout(
        Duration::from_millis(1200),
        tokio::net::TcpStream::connect((host.as_str(), port)),
    )
    .await
    .is_ok_and(|res| res.is_ok());

    let mut cache = state.direct_host_reach_cache.write().await;
    if cache.len() >= 128 {
        cache.clear();
    }
    cache.insert(cache_key, (Instant::now(), ok));
    ok
}

fn percent_encode_component(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 8);
    for b in raw.bytes() {
        let keep = matches!(b, b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~');
        if keep {
            out.push(b as char);
        } else {
            out.push('%');
            out.push_str(&format!("{b:02X}"));
        }
    }
    out
}

fn reorder_detail_links(detail: &mut CinemaDetail, quality_pref: &str) {
    sort_links(&mut detail.sources, quality_pref);
    for season in &mut detail.seasons {
        for ep in &mut season.episodes {
            sort_links(&mut ep.links, quality_pref);
        }
    }
}

fn parse_summary_list(val: &Value) -> Vec<CinemaSummary> {
    let mut out = Vec::new();
    if let Some(arr) = val.get("data").and_then(|v| v.as_array()) {
        for row in arr {
            if let Some(s) = parse_summary_item(row) {
                out.push(s);
            }
        }
    }
    out
}

fn parse_summary_item(v: &Value) -> Option<CinemaSummary> {
    let id = json_i64(v.get("id"));
    if id <= 0 {
        return None;
    }
    let raw_type = v.get("type").and_then(|x| x.as_str()).unwrap_or("movie");
    let media_type = if raw_type == "serie" || raw_type == "series" {
        String::from("serie")
    } else {
        String::from("movie")
    };
    let title = json_str(v.get("title"));
    let persian_title = json_str(v.get("persian_title"));
    let year = v
        .get("year")
        .and_then(|y| {
            y.as_i64()
                .or_else(|| y.as_str().and_then(|s| s.trim().parse().ok()))
        })
        .filter(|&y| y > 1800);
    let imdb = json_f64(v.get("imdb"));
    let rating = json_f64(v.get("rating"));
    let duration_text = json_str(v.get("duration"));
    let duration_secs = parse_cinema_duration_secs(&duration_text);
    let classification = json_str(v.get("classification"));
    let image = json_str(v.get("image"));
    let cover = json_str(v.get("cover"));
    let genres = extract_terms(v.get("genres"));
    let countries = extract_terms(v.get("countries"));

    Some(CinemaSummary {
        id,
        media_type,
        title,
        persian_title,
        year,
        imdb,
        rating,
        duration_text,
        duration_secs,
        classification,
        image,
        cover,
        genres,
        countries,
    })
}

fn parse_detail_value(v: &Value, fallback_type: &str) -> Result<CinemaDetail> {
    let mut summary = parse_summary_item(v)
        .ok_or_else(|| anyhow!("فرمت اطلاعات دریافتی از سرور معتبر نیست."))?;
    if summary.media_type.is_empty() {
        summary.media_type = fallback_type.to_string();
    }
    let description = clean_description(&json_str(v.get("description")));
    let links_enabled = v
        .get("links_enabled")
        .and_then(|x| x.as_bool())
        .unwrap_or(true);
    let seasons_enabled = v
        .get("seasons_enabled")
        .and_then(|x| x.as_bool())
        .unwrap_or(true);

    let mut cast = Vec::new();
    if let Some(arr) = v.get("cast").and_then(|c| c.as_array()) {
        for c in arr.iter().take(12) {
            let name = json_str(c.get("name").or_else(|| c.get("star_name")));
            if name.is_empty() {
                continue;
            }
            let role = json_str(c.get("role").or_else(|| c.get("character")));
            cast.push(CinemaCastMember { name, role });
        }
    }

    let mut sources = Vec::new();
    let mut trailer = None;
    if let Some(tr_url) = v
        .get("trailer_url")
        .and_then(|u| u.as_str())
        .map(str::trim)
        .filter(|s| s.starts_with("http://") || s.starts_with("https://"))
    {
        trailer = Some(CinemaSourceLink {
            id: 0,
            quality: String::from("تیزر / پیش‌نمایش"),
            format_type: String::from("mp4"),
            url: tr_url.to_string(),
            is_trailer: true,
            is_dubbed: false,
            resolution: 720,
            stream_sig: json_str(v.get("trailer_stream_sig")).trim().to_string(),
        });
    }
    if links_enabled
        && let Some(arr) = v.get("sources").and_then(|s| s.as_array())
    {
        for raw in arr {
            if let Some(link) = parse_source_link(raw) {
                if link.is_trailer {
                    if trailer.is_none() {
                        trailer = Some(link);
                    }
                } else {
                    sources.push(link);
                }
            }
        }
    }

    let mut seasons = Vec::new();
    if seasons_enabled
        && let Some(arr) = v.get("seasons").and_then(|s| s.as_array())
    {
        for (idx, s) in arr.iter().enumerate() {
            let sid = json_i64(s.get("id"));
            let mut stitle = json_str(s.get("title"));
            if stitle.is_empty() {
                stitle = format!("فصل {}", idx + 1);
            }
            let mut episodes = Vec::new();
            if let Some(earr) = s.get("episodes").and_then(|e| e.as_array()) {
                for (eidx, ep) in earr.iter().enumerate() {
                    let eid = json_i64(ep.get("id"));
                    let mut etitle = json_str(ep.get("title"));
                    if etitle.is_empty() {
                        etitle = format!("قسمت {}", eidx + 1);
                    }
                    let edesc = clean_description(&json_str(ep.get("description")));
                    let edur_text = json_str(ep.get("duration"));
                    let edur_secs = parse_cinema_duration_secs(&edur_text);
                    let mut links = Vec::new();
                    if let Some(larr) = ep.get("links").and_then(|l| l.as_array()) {
                        for raw_link in larr {
                            if let Some(parsed) = parse_source_link(raw_link)
                                && !parsed.is_trailer
                            {
                                links.push(parsed);
                            }
                        }
                    }
                    if !links.is_empty() {
                        episodes.push(CinemaEpisode {
                            id: eid,
                            title: etitle,
                            description: edesc,
                            duration_text: edur_text,
                            duration_secs: edur_secs,
                            links,
                        });
                    }
                }
            }
            if !episodes.is_empty() {
                seasons.push(CinemaSeason {
                    id: sid,
                    title: stitle,
                    episodes,
                });
            }
        }
    }

    Ok(CinemaDetail {
        summary,
        description,
        cast,
        links_enabled,
        seasons_enabled,
        sources,
        trailer,
        seasons,
    })
}

fn parse_source_link(raw: &Value) -> Option<CinemaSourceLink> {
    let url = json_str(raw.get("url")).trim().to_string();
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return None;
    }
    let id = json_i64(raw.get("id"));
    let raw_quality = json_str(raw.get("quality"));
    let format_type = json_str(raw.get("type")).to_lowercase();
    let lower_q = raw_quality.to_lowercase();
    let lower_u = url.to_lowercase();

    let is_trailer = raw_quality.contains("تیزر")
        || lower_q.contains("trailer")
        || lower_u.contains("trailer");
    let is_dubbed = raw_quality.contains("دوبله")
        || lower_q.contains("dub")
        || lower_q.contains("farsi")
        || lower_u.contains("duble");
    let resolution = detect_resolution(&raw_quality, &url);
    let quality = normalize_quality_label(&raw_quality, &format_type, resolution, is_dubbed, is_trailer);
    let stream_sig = json_str(raw.get("stream_sig")).trim().to_string();

    Some(CinemaSourceLink {
        id,
        quality,
        format_type,
        url,
        is_trailer,
        is_dubbed,
        resolution,
        stream_sig,
    })
}

fn detect_resolution(quality: &str, url: &str) -> i32 {
    for hay in [quality, url] {
        let low = hay.to_lowercase();
        for res in [2160, 1080, 720, 480, 360] {
            if low.contains(&res.to_string()) {
                return res;
            }
        }
    }
    720
}

fn normalize_quality_label(
    raw: &str,
    format_type: &str,
    res: i32,
    is_dubbed: bool,
    is_trailer: bool,
) -> String {
    let trimmed = raw.trim();
    if !trimmed.is_empty() {
        return trimmed.to_string();
    }
    if is_trailer {
        return String::from("تیزر / پیش‌نمایش");
    }
    let prefix = if is_dubbed { "دوبله " } else { "" };
    if format_type.is_empty() {
        format!("{prefix}{res}p")
    } else {
        format!("{prefix}{res}p ({format_type})")
    }
}

pub fn sort_links(links: &mut [CinemaSourceLink], pref: &str) {
    links.sort_by(|a, b| compare_links(a, b, pref));
}

fn compare_links(a: &CinemaSourceLink, b: &CinemaSourceLink, pref: &str) -> Ordering {
    score_link(b, pref)
        .cmp(&score_link(a, pref))
        .then_with(|| a.id.cmp(&b.id))
}

pub fn cache_key_for_item(
    media_type: &str,
    item_id: i64,
    season_num: usize,
    episode_num: usize,
    resolution: i32,
    is_dubbed: bool,
) -> String {
    let prefix = if media_type == "serie" || media_type == "series" {
        's'
    } else {
        'm'
    };
    let lang = if is_dubbed { "d" } else { "s" };
    format!("{prefix}:{item_id}:{season_num}:{episode_num}:{resolution}:{lang}")
}

/// Checks available bytes on the filesystem containing `dir`.
pub async fn available_disk_bytes(dir: &Path) -> Option<u64> {
    let out = tokio::process::Command::new("df")
        .arg("-B1")
        .arg("--output=avail")
        .arg(dir)
        .output()
        .await
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    text.lines()
        .filter_map(|line| line.trim().parse::<u64>().ok())
        .next_back()
}

/// Probes remote media size using HEAD with a lightweight 1-byte Range fallback.
pub async fn probe_remote_content_length(http: &reqwest::Client, url: &str) -> Option<u64> {
    if let Ok(resp) = http
        .head(url)
        .timeout(Duration::from_secs(4))
        .send()
        .await
        && resp.status().is_success()
    {
        if let Some(len) = resp.content_length().filter(|&n| n > 0) {
            return Some(len);
        }
        if let Some(h) = resp
            .headers()
            .get(CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.trim().parse::<u64>().ok())
            .filter(|&n| n > 0)
        {
            return Some(h);
        }
    }
    if let Ok(resp) = http
        .get(url)
        .header(RANGE, "bytes=0-0")
        .timeout(Duration::from_secs(4))
        .send()
        .await
        && (resp.status().is_success() || resp.status().as_u16() == 206)
        && let Some(cr) = resp.headers().get(CONTENT_RANGE).and_then(|v| v.to_str().ok())
        && let Some((_, total_str)) = cr.rsplit_once('/')
        && let Ok(total) = total_str.trim().parse::<u64>()
        && total > 0
    {
        return Some(total);
    }
    None
}

/// Streams a remote video file directly to disk without buffering it in RAM,
/// aborting cleanly if its size exceeds `max_bytes`.
pub async fn download_url_to_file_bounded(
    http: &reqwest::Client,
    url: &str,
    dest: &Path,
    max_bytes: u64,
) -> Result<u64> {
    let mut resp = http
        .get(url)
        .timeout(Duration::from_secs(3600))
        .send()
        .await
        .map_err(|e| anyhow!("خطا در اتصال به سرور فایل: {e}"))?;
    if !resp.status().is_success() {
        return Err(anyhow!("خطای سرور فایل (کد {})", resp.status().as_u16()));
    }
    if let Some(expected) = resp.content_length()
        && expected > max_bytes
    {
        let mb = expected / (1024 * 1024);
        return Err(anyhow!(
            "حجم این نسخه ({mb} مگابایت) بیشتر از سقف مجاز تلگرام است؛ کیفیت پایین تر را انتخاب کنید."
        ));
    }

    let mut file = tokio::fs::File::create(dest).await?;
    let mut written: u64 = 0;
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| anyhow!("قطع ارتباط هنگام دریافت فایل: {e}"))?
    {
        written = written.saturating_add(chunk.len() as u64);
        if written > max_bytes {
            let _ = file.flush().await;
            drop(file);
            let _ = tokio::fs::remove_file(dest).await;
            return Err(anyhow!(
                "حجم فایل از سقف ۱۹۵۰ مگابایت تلگرام بیشتر است؛ کیفیت پایین تر را انتخاب کنید."
            ));
        }
        file.write_all(&chunk).await?;
    }
    file.flush().await?;
    if written < 64 * 1024 {
        let _ = tokio::fs::remove_file(dest).await;
        return Err(anyhow!("فایل دریافتی ناقص یا خالی بود."));
    }
    Ok(written)
}

fn is_hevc_label(quality: &str, url: &str) -> bool {
    let q = quality.to_ascii_lowercase();
    let u = url.to_ascii_lowercase();
    [q.as_str(), u.as_str()].into_iter().any(|s| {
        s.contains("x265")
            || s.contains("hevc")
            || s.contains("h265")
            || s.contains("h.265")
            || s.contains("10bit")
            || s.contains("10-bit")
    })
}

fn score_link(link: &CinemaSourceLink, pref: &str) -> i32 {
    let mut score = 0;
    if link.format_type == "mp4" {
        score += 15;
    }
    let hevc = is_hevc_label(&link.quality, &link.url);
    match pref {
        "dubbed" => {
            if link.is_dubbed {
                score += 120;
            }
            if link.resolution == 720 {
                score += 40;
            } else if link.resolution == 1080 {
                score += 25;
            } else if link.resolution == 480 {
                score += 15;
            }
            if hevc {
                score -= 25;
            }
        }
        "high" | "1080p" => {
            score += match link.resolution {
                2160 => 110,
                1080 => 100,
                720 => 65,
                480 => 30,
                _ => 10,
            };
            if link.is_dubbed {
                score += 20;
            }
        }
        "eco" => {
            score += match link.resolution {
                480 => 110,
                360 => 95,
                720 => 65,
                1080 => 20,
                _ => 30,
            };
            if link.is_dubbed {
                score += 18;
            }
            if hevc {
                score -= 50;
            }
        }
        "audio" => {
            score += match link.resolution {
                360 => 110,
                480 => 100,
                720 => 75,
                1080 => 30,
                _ => 40,
            };
            if link.is_dubbed {
                score += 25;
            }
            if hevc {
                score -= 40;
            }
        }
        _ => {
            // Balanced default for smooth Telegram WebRTC voice-call streaming
            score += match link.resolution {
                720 => 100,
                480 => 75,
                1080 => 50,
                360 => 40,
                _ => 20,
            };
            if link.is_dubbed {
                score += 18;
            }
            if hevc {
                score -= 45;
            }
        }
    }
    score
}

/// Parses human duration strings from Movra such as `"148"`, `"148 دقیقه"`,
/// `"02:28:15"`, `"1h 45m"`, or `"45m"` into total seconds.
pub fn parse_cinema_duration_secs(raw: &str) -> i64 {
    let trimmed = normalize_persian_digits(raw.trim());
    if trimmed.is_empty() {
        return 0;
    }

    if trimmed.contains(':') {
        let parts: Vec<i64> = trimmed
            .split(':')
            .filter_map(|p| p.trim().parse::<i64>().ok())
            .collect();
        return match parts.as_slice() {
            [h, m, s] => (h * 3600 + m * 60 + s).max(0),
            [m, s] => (m * 60 + s).max(0),
            _ => 0,
        };
    }

    let low = trimmed.to_lowercase();
    if low.contains('h') || low.contains("ساعت") {
        let mut total = 0_i64;
        let mut current = String::new();
        for ch in low.chars() {
            if ch.is_ascii_digit() {
                current.push(ch);
            } else if !current.is_empty() {
                let n = current.parse::<i64>().unwrap_or(0);
                current.clear();
                if ch == 'h' || ch == 'س' {
                    total += n * 3600;
                } else if ch == 's' || ch == 'ث' {
                    total += n;
                } else {
                    total += n * 60;
                }
            }
        }
        if !current.is_empty() {
            total += current.parse::<i64>().unwrap_or(0) * 60;
        }
        if total > 0 {
            return total;
        }
    }

    let digits: String = low.chars().filter(|c| c.is_ascii_digit()).collect();
    if let Ok(mins_or_secs) = digits.parse::<i64>() {
        // Movra stores movie/episode duration in minutes (e.g. "128" or "128 min")
        if mins_or_secs > 0 && mins_or_secs <= 600 {
            return mins_or_secs * 60;
        }
        return mins_or_secs.max(0);
    }
    0
}

fn normalize_persian_digits(input: &str) -> String {
    input
        .chars()
        .map(|c| match c {
            '۰'..='۹' => char::from(b'0' + (c as u32 - '۰' as u32) as u8),
            '٠'..='٩' => char::from(b'0' + (c as u32 - '٠' as u32) as u8),
            _ => c,
        })
        .collect()
}

fn clean_description(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut in_tag = false;
    for ch in raw.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    let decoded = out
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&lt;", "<")
        .replace("&gt;", ">");
    decoded
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn extract_terms(val: Option<&Value>) -> Vec<String> {
    let mut out = Vec::new();
    let Some(arr) = val.and_then(|v| v.as_array()) else {
        return out;
    };
    for item in arr {
        let s = if let Some(txt) = item.as_str() {
            txt.trim().to_string()
        } else {
            json_str(item.get("title").or_else(|| item.get("name")))
        };
        if !s.is_empty() && !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

fn json_str(val: Option<&Value>) -> String {
    val.and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or("")
        .to_string()
}

fn json_i64(val: Option<&Value>) -> i64 {
    let Some(v) = val else {
        return 0;
    };
    v.as_i64()
        .or_else(|| v.as_u64().and_then(|u| i64::try_from(u).ok()))
        .or_else(|| v.as_str().and_then(|s| s.trim().parse::<i64>().ok()))
        .unwrap_or(0)
}

fn json_f64(val: Option<&Value>) -> f64 {
    let Some(v) = val else {
        return 0.0;
    };
    v.as_f64()
        .or_else(|| v.as_str().and_then(|s| s.trim().parse::<f64>().ok()))
        .filter(|x| x.is_finite())
        .unwrap_or(0.0)
}

pub fn summarize_access_mode(mode: &str) -> &'static str {
    match mode {
        "admins" => "فقط مدیران پلیر",
        "everyone" => "همه اعضا (کنترل با درخواست‌کننده)",
        _ => "جستجو آزاد / پخش فقط مدیران",
    }
}

pub fn summarize_quality_pref(pref: &str) -> &'static str {
    match pref {
        "dubbed" => "اولویت دوبله فارسی",
        "high" | "1080p" => "بالاترین کیفیت (1080p)",
        "eco" => "کم‌مصرف و پایدار (360p/480p)",
        "audio" => "فقط صدا (فوق‌سبک)",
        _ => "متعادل 720p/480p (پیشنهادی ویس‌کال)",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_durations_in_various_formats() {
        assert_eq!(parse_cinema_duration_secs("148"), 148 * 60);
        assert_eq!(parse_cinema_duration_secs("۱۲۰ دقیقه"), 120 * 60);
        assert_eq!(parse_cinema_duration_secs("142 min"), 142 * 60);
        assert_eq!(parse_cinema_duration_secs("02:15:30"), 2 * 3600 + 15 * 60 + 30);
        assert_eq!(parse_cinema_duration_secs("45:10"), 45 * 60 + 10);
        assert_eq!(parse_cinema_duration_secs("1h 30m"), 5400);
        assert_eq!(parse_cinema_duration_secs(""), 0);
    }

    #[test]
    fn sorts_qualities_according_to_group_preference() {
        let raw_1080 = json!({
            "id": 1, "quality": "1080 زیرنویس", "type": "mkv", "url": "https://cdn.example.com/1080.mkv"
        });
        let raw_720 = json!({
            "id": 2, "quality": "720 زیرنویس", "type": "mp4", "url": "https://cdn.example.com/720.mp4"
        });
        let raw_dub = json!({
            "id": 3, "quality": "720 دوبله فارسی", "type": "mp4", "url": "https://cdn.example.com/dub.mp4"
        });
        let raw_trailer = json!({
            "id": 4, "quality": "تیزر", "type": "mp4", "url": "https://cdn.example.com/trailer.mp4"
        });

        let l1080 = parse_source_link(&raw_1080).unwrap();
        let l720 = parse_source_link(&raw_720).unwrap();
        let ldub = parse_source_link(&raw_dub).unwrap();
        let ltrailer = parse_source_link(&raw_trailer).unwrap();
        assert!(ltrailer.is_trailer);
        assert!(ldub.is_dubbed);

        let mut list = vec![l1080.clone(), l720.clone(), ldub.clone()];
        sort_links(&mut list, "high");
        assert_eq!(list[0].resolution, 1080);

        sort_links(&mut list, "dubbed");
        assert!(list[0].is_dubbed);

        let mut list2 = vec![l1080, l720];
        sort_links(&mut list2, "balanced");
        assert_eq!(list2[0].resolution, 720);
    }

    #[test]
    fn parses_detail_with_null_episode_quality_and_trailer() {
        let payload = json!({
            "id": 42,
            "type": "serie",
            "title": "Breaking Bad",
            "persian_title": "بریکینگ بد",
            "year": 2008,
            "imdb": 9.5,
            "rating": 9.1,
            "duration": "47 دقیقه",
            "classification": "TV-MA",
            "image": "https://example.com/poster.jpg",
            "cover": "https://example.com/cover.jpg",
            "genres": [{"id": 1, "title": "درام"}, "جنایی"],
            "countries": [{"id": 2, "title": "آمریکا"}],
            "description": "<p>داستان معلم شیمی</p>",
            "links_enabled": true,
            "seasons_enabled": true,
            "sources": [
                {"id": 10, "quality": "تیزر", "type": "mp4", "url": "https://cdn.example.com/t.mp4"}
            ],
            "cast": [{"name": "Bryan Cranston", "role": "Walter White"}],
            "seasons": [
                {
                    "id": 1,
                    "title": "فصل 1",
                    "episodes": [
                        {
                            "id": 100,
                            "title": "قسمت 1",
                            "duration": "58",
                            "description": "Pilot",
                            "links": [
                                {"id": 99, "quality": null, "type": "mp4", "url": "https://cdn.example.com/s01e01_720.mp4"}
                            ]
                        }
                    ]
                }
            ]
        });

        let detail = parse_detail_value(&payload, "serie").unwrap();
        assert_eq!(detail.summary.persian_title, "بریکینگ بد");
        assert_eq!(detail.summary.genres, vec!["درام", "جنایی"]);
        assert!(detail.trailer.is_some());
        assert_eq!(detail.seasons.len(), 1);
        assert_eq!(detail.seasons[0].episodes[0].links[0].quality, "720p (mp4)");
        assert_eq!(detail.seasons[0].episodes[0].duration_secs, 58 * 60);
    }

    #[test]
    fn detail_cache_keys_round_trip() {
        assert_eq!(detail_cache_key("movie", 501), "m501");
        assert_eq!(detail_cache_key("serie", 77), "s77");
        assert_eq!(parse_detail_cache_key("m501"), Some(("movie", 501)));
        assert_eq!(parse_detail_cache_key("s77"), Some(("serie", 77)));
        assert_eq!(parse_detail_cache_key("x12"), None);
    }

    #[test]
    fn detects_botguard_html_and_firewall_403_clearly() {
        let bg = decode_api_response(
            200,
            "<html><meta name=\"generator\" content=\"mfm-botguard-challenge\"></html>",
        );
        match bg {
            Err((c, msg)) => {
                assert_eq!(c, "botguard_challenge");
                assert!(!msg.contains("BotGuard"));
                assert!(!msg.contains("MovraCinemaRelay"));
            }
            Ok(_) => panic!("expected challenge error"),
        }

        let waf = decode_api_response(403, "<!DOCTYPE html><title>403 Forbidden</title>");
        match waf {
            Err((c, msg)) => {
                assert_eq!(c, "http_403");
                assert!(!msg.contains("403"));
                assert!(!msg.contains("JSON"));
            }
            Ok(_) => panic!("expected waf error"),
        }

        let ok = decode_api_response(200, r#"{"status":"ok","data":[]}"#);
        assert!(ok.is_ok());
    }

    #[test]
    fn hevc_penalized_in_balanced_and_eco_audio_modes_work() {
        let h264_720 = parse_source_link(&json!({
            "id": 10, "quality": "720p WebDL", "type": "mp4", "url": "https://cdn.example.com/film.720p.mp4"
        })).unwrap();
        let hevc_720 = parse_source_link(&json!({
            "id": 11, "quality": "720p x265 10bit", "type": "mkv", "url": "https://cdn.example.com/film.720p.x265.mkv"
        })).unwrap();
        let h264_480 = parse_source_link(&json!({
            "id": 12, "quality": "480p", "type": "mp4", "url": "https://cdn.example.com/film.480p.mp4"
        })).unwrap();

        let mut balanced = vec![hevc_720.clone(), h264_720.clone()];
        sort_links(&mut balanced, "balanced");
        assert_eq!(balanced[0].id, 10);

        let mut eco = vec![h264_720, hevc_720, h264_480];
        sort_links(&mut eco, "eco");
        assert_eq!(eco[0].id, 12);

        assert_eq!(cache_key_for_item("movie", 501, 0, 0, 720, false), "m:501:0:0:720:s");
        assert_eq!(cache_key_for_item("serie", 77, 2, 5, 480, true), "s:77:2:5:480:d");
    }
}
