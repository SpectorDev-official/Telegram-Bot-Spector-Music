use std::time::Duration;

use ferogram::{tl, update::IncomingMessage};
use reqwest::multipart::{Form, Part};
use serde_json::{Map, Value, json};
use tracing::warn;

use crate::emoji;
use crate::markups::{Btn, to_bot_api_reply_markup_json_with};

const DEFAULT_BOT_API_BASE: &str = "https://api.telegram.org";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReplyTarget {
    pub message_id: Option<i32>,
    pub thread_id: Option<i32>,
}

impl ReplyTarget {
    pub fn none() -> Self {
        Self::default()
    }

    pub fn on(message_id: i32) -> Self {
        Self {
            message_id: (message_id != 0).then_some(message_id),
            thread_id: None,
        }
    }

    pub fn from_msg(msg: &IncomingMessage) -> Self {
        let thread_id = match &msg.raw {
            tl::enums::Message::Message(m) => m.reply_to.as_ref().and_then(|r| match r {
                tl::enums::MessageReplyHeader::MessageReplyHeader(h) if h.forum_topic => {
                    h.reply_to_top_id.or(h.reply_to_msg_id)
                }
                _ => None,
            }),
            _ => None,
        };
        Self {
            message_id: Some(msg.id()),
            thread_id,
        }
    }
}

#[derive(Debug, Clone)]
pub enum RichMediaSource {
    FileIdOrUrl(String),
    Bytes {
        filename: String,
        mime: String,
        data: Vec<u8>,
    },
}

#[derive(Debug, Clone)]
pub struct RichMediaAttachment {
    pub id: String,
    pub kind: &'static str, // "photo" | "animation" | "document" | "video" | "audio"
    pub source: RichMediaSource,
}

impl RichMediaAttachment {
    pub fn photo_bytes(id: impl Into<String>, filename: impl Into<String>, data: Vec<u8>) -> Self {
        Self {
            id: id.into(),
            kind: "photo",
            source: RichMediaSource::Bytes {
                filename: filename.into(),
                mime: String::from("image/jpeg"),
                data,
            },
        }
    }

    pub fn photo_ref(id: impl Into<String>, media_ref: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            kind: "photo",
            source: RichMediaSource::FileIdOrUrl(media_ref.into()),
        }
    }

    pub fn media_bytes(
        id: impl Into<String>,
        kind: &'static str,
        filename: impl Into<String>,
        mime: impl Into<String>,
        data: Vec<u8>,
    ) -> Self {
        Self {
            id: id.into(),
            kind,
            source: RichMediaSource::Bytes {
                filename: filename.into(),
                mime: mime.into(),
                data,
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BotApiError {
    RateLimited(u64),
    NotModified,
    Api { code: i64, description: String },
    Transport(String),
}

impl std::fmt::Display for BotApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::RateLimited(s) => write!(f, "FLOOD_WAIT_{s}"),
            Self::NotModified => write!(f, "MESSAGE_NOT_MODIFIED"),
            Self::Api { code, description } => write!(f, "Bot API {code}: {description}"),
            Self::Transport(msg) => write!(f, "Transport error: {msg}"),
        }
    }
}

impl std::error::Error for BotApiError {}

pub async fn get_me_bot_info(http: &reqwest::Client, bot_token: &str) -> Result<Value, BotApiError> {
    call_bot_api_json(http, bot_token, "getMe", &json!({}), false).await
}

pub async fn chat_has_premium_signals(
    http: &reqwest::Client,
    bot_token: &str,
    chat_id: i64,
) -> bool {
    let Ok(chat) = call_bot_api_json(
        http,
        bot_token,
        "getChat",
        &json!({ "chat_id": chat_id }),
        false,
    )
    .await
    else {
        return false;
    };
    chat.get("emoji_status_custom_emoji_id").is_some()
        || chat.get("background_custom_emoji_id").is_some()
        || chat.get("profile_background_custom_emoji_id").is_some()
}

pub fn build_reply_parameters_json(reply: ReplyTarget) -> Option<Value> {
    let rid = reply.message_id?;
    if rid == 0 {
        return None;
    }
    Some(json!({
        "message_id": rid,
        "allow_sending_without_reply": true,
    }))
}

pub fn build_rich_message_object(
    html: &str,
    media: &[RichMediaAttachment],
    is_rtl: bool,
) -> Value {
    let mut obj = Map::new();
    obj.insert(String::from("html"), Value::String(html.to_string()));
    obj.insert(String::from("is_rtl"), Value::Bool(is_rtl));

    if !media.is_empty() {
        let items: Vec<Value> = media
            .iter()
            .map(|m| {
                let media_str = match &m.source {
                    RichMediaSource::FileIdOrUrl(s) => s.clone(),
                    RichMediaSource::Bytes { .. } => format!("attach://{}", m.id),
                };
                json!({
                    "id": m.id,
                    "media": {
                        "type": m.kind,
                        "media": media_str,
                    }
                })
            })
            .collect();
        obj.insert(String::from("media"), Value::Array(items));
    }

    Value::Object(obj)
}

fn has_binary_parts(media: &[RichMediaAttachment]) -> bool {
    media
        .iter()
        .any(|m| matches!(m.source, RichMediaSource::Bytes { .. }))
}

fn parse_bot_api_response(json_val: &Value) -> Result<Value, BotApiError> {
    if json_val.get("ok").and_then(Value::as_bool).unwrap_or(false) {
        return Ok(json_val.get("result").cloned().unwrap_or(Value::Null));
    }

    let code = json_val
        .get("error_code")
        .and_then(Value::as_i64)
        .unwrap_or(400);
    let description = json_val
        .get("description")
        .and_then(Value::as_str)
        .unwrap_or("Unknown Bot API error")
        .to_string();

    if description.to_lowercase().contains("message is not modified") {
        return Err(BotApiError::NotModified);
    }

    if code == 429
        && let Some(retry_after) = json_val
            .get("parameters")
            .and_then(|p| p.get("retry_after"))
            .and_then(Value::as_u64)
    {
        return Err(BotApiError::RateLimited(retry_after));
    }

    Err(BotApiError::Api { code, description })
}

async fn call_bot_api_json(
    http: &reqwest::Client,
    bot_token: &str,
    method: &str,
    payload: &Value,
    wait_on_rate_limit: bool,
) -> Result<Value, BotApiError> {
    call_bot_api_json_at(
        http,
        DEFAULT_BOT_API_BASE,
        bot_token,
        method,
        payload,
        wait_on_rate_limit,
    )
    .await
}

async fn call_bot_api_json_at(
    http: &reqwest::Client,
    base_url: &str,
    bot_token: &str,
    method: &str,
    payload: &Value,
    wait_on_rate_limit: bool,
) -> Result<Value, BotApiError> {
    let base = base_url.trim_end_matches('/');
    let url = format!("{base}/bot{bot_token}/{method}");
    for attempt in 0..3 {
        let resp = match http.post(&url).json(payload).send().await {
            Ok(r) => r,
            Err(e) => {
                if attempt < 2 && (e.is_timeout() || e.is_connect()) {
                    tokio::time::sleep(Duration::from_millis(350 * (attempt + 1) as u64)).await;
                    continue;
                }
                return Err(BotApiError::Transport(e.to_string()));
            }
        };
        let status = resp.status();
        let val: Value = match resp.json().await {
            Ok(v) => v,
            Err(e) => {
                if attempt < 2 && status.is_server_error() {
                    tokio::time::sleep(Duration::from_millis(400 * (attempt + 1) as u64)).await;
                    continue;
                }
                return Err(BotApiError::Transport(e.to_string()));
            }
        };
        match parse_bot_api_response(&val) {
            Ok(res) => return Ok(res),
            Err(BotApiError::RateLimited(wait_s))
                if attempt < 2 && wait_on_rate_limit && wait_s <= 25 =>
            {
                warn!("Waiting {wait_s}s for Bot API rate limit on {method}");
                tokio::time::sleep(Duration::from_millis(wait_s * 1000 + 400)).await;
            }
            Err(BotApiError::Api { code, ref description })
                if attempt < 2 && code >= 500 =>
            {
                warn!("Retrying Bot API {method} after {code}: {description}");
                tokio::time::sleep(Duration::from_millis(400 * (attempt + 1) as u64)).await;
            }
            Err(e) => return Err(e),
        }
    }
    Err(BotApiError::Transport(String::from("Bot API retry exhausted")))
}

async fn call_bot_api_multipart_at(
    http: &reqwest::Client,
    base_url: &str,
    bot_token: &str,
    method: &str,
    fields: &[(String, String)],
    media: &[RichMediaAttachment],
    wait_on_rate_limit: bool,
) -> Result<Value, BotApiError> {
    let base = base_url.trim_end_matches('/');
    let url = format!("{base}/bot{bot_token}/{method}");
    for attempt in 0..3 {
        let mut form = Form::new();
        for (k, v) in fields {
            form = form.text(k.clone(), v.clone());
        }
        for item in media {
            if let RichMediaSource::Bytes {
                filename,
                mime,
                data,
            } = &item.source
            {
                let part = Part::bytes(data.clone())
                    .file_name(filename.clone())
                    .mime_str(mime)
                    .map_err(|e| BotApiError::Transport(e.to_string()))?;
                form = form.part(item.id.clone(), part);
            }
        }
        let resp = match http.post(&url).multipart(form).send().await {
            Ok(r) => r,
            Err(e) => {
                if attempt < 2 && (e.is_timeout() || e.is_connect()) {
                    tokio::time::sleep(Duration::from_millis(350 * (attempt + 1) as u64)).await;
                    continue;
                }
                return Err(BotApiError::Transport(e.to_string()));
            }
        };
        let status = resp.status();
        let val: Value = match resp.json().await {
            Ok(v) => v,
            Err(e) => {
                if attempt < 2 && status.is_server_error() {
                    tokio::time::sleep(Duration::from_millis(400 * (attempt + 1) as u64)).await;
                    continue;
                }
                return Err(BotApiError::Transport(e.to_string()));
            }
        };
        match parse_bot_api_response(&val) {
            Ok(res) => return Ok(res),
            Err(BotApiError::RateLimited(wait_s))
                if attempt < 2 && wait_on_rate_limit && wait_s <= 25 =>
            {
                warn!("Waiting {wait_s}s for Bot API rate limit on multipart {method}");
                tokio::time::sleep(Duration::from_millis(wait_s * 1000 + 400)).await;
            }
            Err(BotApiError::Api { code, ref description })
                if attempt < 2 && code >= 500 =>
            {
                warn!("Retrying Bot API multipart {method} after {code}: {description}");
                tokio::time::sleep(Duration::from_millis(400 * (attempt + 1) as u64)).await;
            }
            Err(e) => return Err(e),
        }
    }
    Err(BotApiError::Transport(String::from(
        "Bot API multipart retry exhausted",
    )))
}

fn extract_msg_id(val: &Value) -> Option<i32> {
    val.get("message_id")
        .and_then(Value::as_i64)
        .map(|n| n as i32)
}

fn is_reply_or_thread_error(err: &BotApiError) -> (bool, bool) {
    if let BotApiError::Api { description, .. } = err {
        let low = description.to_lowercase();
        let bad_thread = low.contains("thread not found");
        let bad_reply = low.contains("message to be replied not found")
            || low.contains("replied message not found")
            || low.contains("reply message not found");
        return (bad_thread, bad_reply);
    }
    (false, false)
}

fn is_custom_emoji_error(err: &BotApiError) -> bool {
    if let BotApiError::Api { description, .. } = err {
        let low = description.to_lowercase();
        return low.contains("custom_emoji")
            || low.contains("custom emoji")
            || low.contains("icon_custom_emoji")
            || low.contains("button_icon")
            || low.contains("tg-emoji")
            || (low.contains("premium") && low.contains("emoji"))
            || (low.contains("document_invalid") && (low.contains("emoji") || low.contains("icon")));
    }
    false
}

#[allow(clippy::too_many_arguments)]
pub async fn send_rich_message(
    http: &reqwest::Client,
    bot_token: &str,
    chat_id: i64,
    reply: ReplyTarget,
    html: &str,
    media: &[RichMediaAttachment],
    rows: Option<&[Vec<Btn>]>,
    disable_notification: bool,
) -> Option<i32> {
    send_rich_message_at(
        http,
        DEFAULT_BOT_API_BASE,
        bot_token,
        chat_id,
        reply,
        html,
        media,
        rows,
        disable_notification,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn send_rich_message_at(
    http: &reqwest::Client,
    base_url: &str,
    bot_token: &str,
    chat_id: i64,
    reply: ReplyTarget,
    html: &str,
    media: &[RichMediaAttachment],
    rows: Option<&[Vec<Btn>]>,
    disable_notification: bool,
) -> Option<i32> {
    let mut active_reply = reply;
    let mut active_html = html.to_string();
    let mut use_premium_buttons = emoji::premium_emojis_enabled();
    for _ in 0..4 {
        match try_send_rich_once(
            http,
            base_url,
            bot_token,
            chat_id,
            active_reply,
            &active_html,
            media,
            rows,
            use_premium_buttons,
            disable_notification,
        )
        .await
        {
            Ok(id) => return Some(id),
            Err(e) => {
                let (bad_thread, bad_reply) = is_reply_or_thread_error(&e);
                let mut changed = false;
                if bad_thread && active_reply.thread_id.take().is_some() {
                    changed = true;
                }
                if bad_reply && active_reply.message_id.take().is_some() {
                    changed = true;
                }
                if !changed && is_custom_emoji_error(&e) {
                    let stripped = emoji::strip_tg_emoji_tags(&active_html);
                    if stripped != active_html || use_premium_buttons {
                        emoji::set_premium_emojis_enabled(false);
                        active_html = stripped;
                        use_premium_buttons = false;
                        changed = true;
                    }
                }
                if changed {
                    continue;
                }
                warn!("sendRichMessage failed in {chat_id} ({e}), trying fallback");
                break;
            }
        }
    }

    // If media was attached (for instance an animation cover or broken URL),
    // try native sendPhoto / sendAnimation first or drop media from rich_message.
    if !media.is_empty() {
        if let Some(first) = media.first()
            && let Ok(id) = try_send_media_caption_fallback(
                http,
                base_url,
                bot_token,
                chat_id,
                active_reply,
                &active_html,
                first,
                rows,
                use_premium_buttons,
            )
            .await
        {
            return Some(id);
        }
        let html_no_media = strip_media_blocks(&active_html);
        if let Ok(id) = try_send_rich_once(
            http,
            base_url,
            bot_token,
            chat_id,
            active_reply,
            &html_no_media,
            &[],
            rows,
            use_premium_buttons,
            disable_notification,
        )
        .await
        {
            return Some(id);
        }
    }

    // Final plain-text fallback via standard Bot API sendMessage so user never misses a reply.
    let plain_full = strip_rich_to_plain(&active_html);
    let plain_trimmed = plain_full.trim();
    let plain = if plain_trimmed.is_empty() {
        "•"
    } else {
        truncate_chars(plain_trimmed, 4000)
    };
    let mut payload = Map::new();
    payload.insert(String::from("chat_id"), json!(chat_id));
    payload.insert(String::from("text"), json!(plain));
    if let Some(tid) = active_reply.thread_id {
        payload.insert(String::from("message_thread_id"), json!(tid));
    }
    if let Some(rp) = build_reply_parameters_json(active_reply) {
        payload.insert(String::from("reply_parameters"), rp);
    }
    if let Some(r) = rows
        && !r.is_empty()
    {
        payload.insert(
            String::from("reply_markup"),
            to_bot_api_reply_markup_json_with(r, use_premium_buttons),
        );
    }
    if disable_notification {
        payload.insert(String::from("disable_notification"), json!(true));
    }
    call_bot_api_json_at(
        http,
        base_url,
        bot_token,
        "sendMessage",
        &Value::Object(payload),
        true,
    )
    .await
    .ok()
    .and_then(|v| extract_msg_id(&v))
}

#[allow(clippy::too_many_arguments)]
async fn try_send_rich_once(
    http: &reqwest::Client,
    base_url: &str,
    bot_token: &str,
    chat_id: i64,
    reply: ReplyTarget,
    html: &str,
    media: &[RichMediaAttachment],
    rows: Option<&[Vec<Btn>]>,
    use_premium_buttons: bool,
    disable_notification: bool,
) -> Result<i32, BotApiError> {
    let rich_obj = build_rich_message_object(html, media, true);
    let reply_params = build_reply_parameters_json(reply);
    let markup = rows
        .filter(|r| !r.is_empty())
        .map(|r| to_bot_api_reply_markup_json_with(r, use_premium_buttons));

    let res = if has_binary_parts(media) {
        let mut fields = vec![
            (String::from("chat_id"), chat_id.to_string()),
            (String::from("rich_message"), rich_obj.to_string()),
        ];
        if let Some(tid) = reply.thread_id {
            fields.push((String::from("message_thread_id"), tid.to_string()));
        }
        if let Some(rp) = reply_params {
            fields.push((String::from("reply_parameters"), rp.to_string()));
        }
        if let Some(rm) = markup {
            fields.push((String::from("reply_markup"), rm.to_string()));
        }
        if disable_notification {
            fields.push((String::from("disable_notification"), String::from("true")));
        }
        call_bot_api_multipart_at(
            http,
            base_url,
            bot_token,
            "sendRichMessage",
            &fields,
            media,
            true,
        )
        .await?
    } else {
        let mut payload = Map::new();
        payload.insert(String::from("chat_id"), json!(chat_id));
        payload.insert(String::from("rich_message"), rich_obj);
        if let Some(tid) = reply.thread_id {
            payload.insert(String::from("message_thread_id"), json!(tid));
        }
        if let Some(rp) = reply_params {
            payload.insert(String::from("reply_parameters"), rp);
        }
        if let Some(rm) = markup {
            payload.insert(String::from("reply_markup"), rm);
        }
        if disable_notification {
            payload.insert(String::from("disable_notification"), json!(true));
        }
        call_bot_api_json_at(
            http,
            base_url,
            bot_token,
            "sendRichMessage",
            &Value::Object(payload),
            true,
        )
        .await?
    };

    extract_msg_id(&res).ok_or_else(|| BotApiError::Transport(String::from("Missing message_id")))
}

#[allow(clippy::too_many_arguments)]
async fn try_send_media_caption_fallback(
    http: &reqwest::Client,
    base_url: &str,
    bot_token: &str,
    chat_id: i64,
    reply: ReplyTarget,
    html: &str,
    attachment: &RichMediaAttachment,
    rows: Option<&[Vec<Btn>]>,
    use_premium_buttons: bool,
) -> Result<i32, BotApiError> {
    let (method, field) = match attachment.kind {
        "animation" => ("sendAnimation", "animation"),
        "document" => ("sendDocument", "document"),
        _ => ("sendPhoto", "photo"),
    };
    let plain_full = strip_rich_to_plain(html);
    let caption = truncate_chars(plain_full.trim(), 1000).to_string();
    let reply_params = build_reply_parameters_json(reply);
    let markup = rows
        .filter(|r| !r.is_empty())
        .map(|r| to_bot_api_reply_markup_json_with(r, use_premium_buttons));

    let res = match &attachment.source {
        RichMediaSource::FileIdOrUrl(s) => {
            let mut payload = Map::new();
            payload.insert(String::from("chat_id"), json!(chat_id));
            payload.insert(String::from(field), json!(s));
            if !caption.is_empty() {
                payload.insert(String::from("caption"), json!(caption));
            }
            if let Some(tid) = reply.thread_id {
                payload.insert(String::from("message_thread_id"), json!(tid));
            }
            if let Some(rp) = reply_params {
                payload.insert(String::from("reply_parameters"), rp);
            }
            if let Some(rm) = markup {
                payload.insert(String::from("reply_markup"), rm);
            }
            call_bot_api_json_at(http, base_url, bot_token, method, &Value::Object(payload), true)
                .await?
        }
        RichMediaSource::Bytes { .. } => {
            let mut fields = vec![
                (String::from("chat_id"), chat_id.to_string()),
                (String::from(field), format!("attach://{}", attachment.id)),
            ];
            if !caption.is_empty() {
                fields.push((String::from("caption"), caption));
            }
            if let Some(tid) = reply.thread_id {
                fields.push((String::from("message_thread_id"), tid.to_string()));
            }
            if let Some(rp) = reply_params {
                fields.push((String::from("reply_parameters"), rp.to_string()));
            }
            if let Some(rm) = markup {
                fields.push((String::from("reply_markup"), rm.to_string()));
            }
            call_bot_api_multipart_at(
                http,
                base_url,
                bot_token,
                method,
                &fields,
                std::slice::from_ref(attachment),
                true,
            )
            .await?
        }
    };

    extract_msg_id(&res).ok_or_else(|| BotApiError::Transport(String::from("Missing message_id")))
}

#[allow(clippy::too_many_arguments)]
pub async fn edit_rich_message(
    http: &reqwest::Client,
    bot_token: &str,
    chat_id: i64,
    msg_id: i32,
    html: &str,
    media: &[RichMediaAttachment],
    rows: Option<&[Vec<Btn>]>,
    wait_on_small: bool,
) -> Option<()> {
    edit_rich_message_at(
        http,
        DEFAULT_BOT_API_BASE,
        bot_token,
        chat_id,
        msg_id,
        html,
        media,
        rows,
        wait_on_small,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn edit_rich_message_at(
    http: &reqwest::Client,
    base_url: &str,
    bot_token: &str,
    chat_id: i64,
    msg_id: i32,
    html: &str,
    media: &[RichMediaAttachment],
    rows: Option<&[Vec<Btn>]>,
    wait_on_small: bool,
) -> Option<()> {
    let mut active_html = html.to_string();
    let mut use_premium_buttons = emoji::premium_emojis_enabled();

    match try_edit_rich_once(
        http,
        base_url,
        bot_token,
        chat_id,
        msg_id,
        &active_html,
        media,
        rows,
        use_premium_buttons,
        wait_on_small,
    )
    .await
    {
        Ok(()) | Err(BotApiError::NotModified) => return Some(()),
        Err(e) if is_custom_emoji_error(&e) => {
            emoji::set_premium_emojis_enabled(false);
            active_html = emoji::strip_tg_emoji_tags(&active_html);
            use_premium_buttons = false;
            match try_edit_rich_once(
                http,
                base_url,
                bot_token,
                chat_id,
                msg_id,
                &active_html,
                media,
                rows,
                use_premium_buttons,
                wait_on_small,
            )
            .await
            {
                Ok(()) | Err(BotApiError::NotModified) => return Some(()),
                Err(e2) => {
                    warn!("editMessageText(rich_message) failed after emoji fallback in {chat_id}/{msg_id} ({e2})");
                }
            }
        }
        Err(e) => {
            warn!("editMessageText(rich_message) failed in {chat_id}/{msg_id} ({e})");
        }
    }

    if !media.is_empty() {
        let html_no_media = strip_media_blocks(&active_html);
        match try_edit_rich_once(
            http,
            base_url,
            bot_token,
            chat_id,
            msg_id,
            &html_no_media,
            &[],
            rows,
            use_premium_buttons,
            wait_on_small,
        )
        .await
        {
            Ok(()) | Err(BotApiError::NotModified) => return Some(()),
            Err(_) => {}
        }
    }

    // Fallback to plain editMessageText (or editMessageCaption if the original fell back to media).
    let plain_full = strip_rich_to_plain(&active_html);
    let plain_trimmed = plain_full.trim();
    let plain = if plain_trimmed.is_empty() {
        "•"
    } else {
        truncate_chars(plain_trimmed, 4000)
    };
    let mut payload = Map::new();
    payload.insert(String::from("chat_id"), json!(chat_id));
    payload.insert(String::from("message_id"), json!(msg_id));
    payload.insert(String::from("text"), json!(plain));
    if let Some(r) = rows {
        payload.insert(
            String::from("reply_markup"),
            to_bot_api_reply_markup_json_with(r, use_premium_buttons),
        );
    }
    match call_bot_api_json_at(
        http,
        base_url,
        bot_token,
        "editMessageText",
        &Value::Object(payload),
        wait_on_small,
    )
    .await
    {
        Ok(_) | Err(BotApiError::NotModified) => Some(()),
        Err(_) => {
            let cap = truncate_chars(plain, 1000);
            let mut cap_payload = Map::new();
            cap_payload.insert(String::from("chat_id"), json!(chat_id));
            cap_payload.insert(String::from("message_id"), json!(msg_id));
            cap_payload.insert(String::from("caption"), json!(cap));
            if let Some(r) = rows {
                cap_payload.insert(
                    String::from("reply_markup"),
                    to_bot_api_reply_markup_json_with(r, use_premium_buttons),
                );
            }
            match call_bot_api_json_at(
                http,
                base_url,
                bot_token,
                "editMessageCaption",
                &Value::Object(cap_payload),
                wait_on_small,
            )
            .await
            {
                Ok(_) | Err(BotApiError::NotModified) => Some(()),
                Err(_) => None,
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn try_edit_rich_once(
    http: &reqwest::Client,
    base_url: &str,
    bot_token: &str,
    chat_id: i64,
    msg_id: i32,
    html: &str,
    media: &[RichMediaAttachment],
    rows: Option<&[Vec<Btn>]>,
    use_premium_buttons: bool,
    wait_on_small: bool,
) -> Result<(), BotApiError> {
    let rich_obj = build_rich_message_object(html, media, true);
    let markup = rows.map(|r| to_bot_api_reply_markup_json_with(r, use_premium_buttons));

    if has_binary_parts(media) {
        let mut fields = vec![
            (String::from("chat_id"), chat_id.to_string()),
            (String::from("message_id"), msg_id.to_string()),
            (String::from("rich_message"), rich_obj.to_string()),
        ];
        if let Some(rm) = markup {
            fields.push((String::from("reply_markup"), rm.to_string()));
        }
        let _ = call_bot_api_multipart_at(
            http,
            base_url,
            bot_token,
            "editMessageText",
            &fields,
            media,
            wait_on_small,
        )
        .await?;
    } else {
        let mut payload = Map::new();
        payload.insert(String::from("chat_id"), json!(chat_id));
        payload.insert(String::from("message_id"), json!(msg_id));
        payload.insert(String::from("rich_message"), rich_obj);
        if let Some(rm) = markup {
            payload.insert(String::from("reply_markup"), rm);
        }
        let _ = call_bot_api_json_at(
            http,
            base_url,
            bot_token,
            "editMessageText",
            &Value::Object(payload),
            wait_on_small,
        )
        .await?;
    }
    Ok(())
}

pub async fn edit_reply_markup(
    http: &reqwest::Client,
    bot_token: &str,
    chat_id: i64,
    msg_id: i32,
    rows: &[Vec<Btn>],
    wait_on_small: bool,
) -> Result<(), BotApiError> {
    edit_reply_markup_at(
        http,
        DEFAULT_BOT_API_BASE,
        bot_token,
        chat_id,
        msg_id,
        rows,
        wait_on_small,
    )
    .await
}

pub(crate) async fn edit_reply_markup_at(
    http: &reqwest::Client,
    base_url: &str,
    bot_token: &str,
    chat_id: i64,
    msg_id: i32,
    rows: &[Vec<Btn>],
    wait_on_small: bool,
) -> Result<(), BotApiError> {
    let payload = json!({
        "chat_id": chat_id,
        "message_id": msg_id,
        "reply_markup": to_bot_api_reply_markup_json_with(rows, emoji::premium_emojis_enabled()),
    });
    match call_bot_api_json_at(
        http,
        base_url,
        bot_token,
        "editMessageReplyMarkup",
        &payload,
        wait_on_small,
    )
    .await
    {
        Ok(_) | Err(BotApiError::NotModified) => Ok(()),
        Err(e) if is_custom_emoji_error(&e) => {
            emoji::set_premium_emojis_enabled(false);
            let fallback_payload = json!({
                "chat_id": chat_id,
                "message_id": msg_id,
                "reply_markup": to_bot_api_reply_markup_json_with(rows, false),
            });
            match call_bot_api_json_at(
                http,
                base_url,
                bot_token,
                "editMessageReplyMarkup",
                &fallback_payload,
                wait_on_small,
            )
            .await
            {
                Ok(_) | Err(BotApiError::NotModified) => Ok(()),
                Err(e2) => Err(e2),
            }
        }
        Err(e) => Err(e),
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn send_document_bytes(
    http: &reqwest::Client,
    bot_token: &str,
    chat_id: i64,
    reply: ReplyTarget,
    filename: &str,
    data: Vec<u8>,
    caption_plain_or_html: Option<&str>,
    parse_html: bool,
) -> Result<i32, BotApiError> {
    send_document_bytes_at(
        http,
        DEFAULT_BOT_API_BASE,
        bot_token,
        chat_id,
        reply,
        filename,
        data,
        caption_plain_or_html,
        parse_html,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn send_document_bytes_at(
    http: &reqwest::Client,
    base_url: &str,
    bot_token: &str,
    chat_id: i64,
    reply: ReplyTarget,
    filename: &str,
    data: Vec<u8>,
    caption_plain_or_html: Option<&str>,
    parse_html: bool,
) -> Result<i32, BotApiError> {
    let attachment = RichMediaAttachment::media_bytes(
        "doc",
        "document",
        filename.to_string(),
        "text/plain; charset=utf-8",
        data,
    );
    let build_fields = |cap_opt: Option<&str>| -> Vec<(String, String)> {
        let mut fields = vec![
            (String::from("chat_id"), chat_id.to_string()),
            (String::from("document"), String::from("attach://doc")),
        ];
        if let Some(cap) = cap_opt
            && !cap.trim().is_empty()
        {
            fields.push((
                String::from("caption"),
                truncate_chars(cap.trim(), 1000).to_string(),
            ));
            if parse_html {
                fields.push((String::from("parse_mode"), String::from("HTML")));
            }
        }
        if let Some(tid) = reply.thread_id {
            fields.push((String::from("message_thread_id"), tid.to_string()));
        }
        if let Some(rp) = build_reply_parameters_json(reply) {
            fields.push((String::from("reply_parameters"), rp.to_string()));
        }
        fields
    };

    let fields = build_fields(caption_plain_or_html);
    let res = match call_bot_api_multipart_at(
        http,
        base_url,
        bot_token,
        "sendDocument",
        &fields,
        std::slice::from_ref(&attachment),
        true,
    )
    .await
    {
        Ok(v) => v,
        Err(e) if parse_html && is_custom_emoji_error(&e) => {
            emoji::set_premium_emojis_enabled(false);
            let stripped = caption_plain_or_html.map(emoji::strip_tg_emoji_tags);
            let fallback_fields = build_fields(stripped.as_deref());
            call_bot_api_multipart_at(
                http,
                base_url,
                bot_token,
                "sendDocument",
                &fallback_fields,
                std::slice::from_ref(&attachment),
                true,
            )
            .await?
        }
        Err(e) => return Err(e),
    };
    extract_msg_id(&res).ok_or_else(|| BotApiError::Transport(String::from("Missing message_id")))
}

pub async fn get_user_profile_photo_file_id(
    http: &reqwest::Client,
    bot_token: &str,
    user_id: i64,
) -> Option<String> {
    let payload = json!({
        "user_id": user_id,
        "limit": 1,
    });
    let res = call_bot_api_json(http, bot_token, "getUserProfilePhotos", &payload, false)
        .await
        .ok()?;
    let photos = res.get("photos")?.as_array()?;
    let sizes = photos.first()?.as_array()?;
    sizes
        .last()
        .and_then(|s| s.get("file_id"))
        .and_then(Value::as_str)
        .map(str::to_string)
}

pub fn strip_media_blocks(html: &str) -> String {
    let mut out = html.to_string();
    for (open, close) in [
        ("<figure>", "</figure>"),
        ("<video", "</video>"),
        ("<audio", "</audio>"),
        ("<tg-document", "</tg-document>"),
    ] {
        while let Some(s) = out.find(open) {
            if let Some(e) = out[s..].find(close) {
                out.replace_range(s..s + e + close.len(), "");
            } else {
                break;
            }
        }
    }
    while let Some(s) = out.find("<img ") {
        if let Some(e) = out[s..].find('>') {
            out.replace_range(s..s + e + 1, "");
        } else {
            break;
        }
    }
    out
}

pub fn strip_rich_to_plain(html: &str) -> String {
    let mut s = html
        .replace("<br/>", "\n")
        .replace("<br />", "\n")
        .replace("<br>", "\n")
        .replace("<hr/>", "\n────────\n")
        .replace("<hr>", "\n────────\n")
        .replace("</p>", "\n")
        .replace("</h1>", "\n")
        .replace("</h2>", "\n")
        .replace("</h3>", "\n")
        .replace("</h4>", "\n")
        .replace("</h5>", "\n")
        .replace("</h6>", "\n")
        .replace("</li>", "\n")
        .replace("<li>", "• ")
        .replace("</tr>", "\n")
        .replace("</th>", " | ")
        .replace("</td>", " | ")
        .replace("</footer>", "\n")
        .replace("</blockquote>", "\n")
        .replace("</summary>", "\n")
        .replace("</details>", "\n");

    let mut plain = String::with_capacity(s.len());
    let mut in_tag = false;
    for ch in s.drain(..) {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => plain.push(ch),
            _ => {}
        }
    }
    plain = plain
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&nbsp;", " ")
        .replace("&amp;", "&");

    let lines: Vec<&str> = plain
        .lines()
        .map(str::trim_end)
        .filter(|l| !l.trim().is_empty())
        .collect();
    lines.join("\n")
}

pub fn truncate_chars(s: &str, max_chars: usize) -> &str {
    if max_chars == 0 {
        return "";
    }
    match s.char_indices().nth(max_chars) {
        Some((idx, _)) => &s[..idx],
        None => s,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_rtl_rich_message_with_media_and_reply() {
        let media = vec![RichMediaAttachment::photo_bytes(
            "cover",
            "cover.jpg",
            vec![1, 2, 3],
        )];
        let obj = build_rich_message_object("<figure><img src=\"tg://photo?id=cover\"/></figure><p>سلام</p>", &media, true);
        assert_eq!(obj["is_rtl"], json!(true));
        assert_eq!(obj["media"][0]["id"], json!("cover"));
        assert_eq!(obj["media"][0]["media"]["type"], json!("photo"));
        assert_eq!(obj["media"][0]["media"]["media"], json!("attach://cover"));

        let rp = build_reply_parameters_json(ReplyTarget::on(42)).unwrap();
        assert_eq!(rp["message_id"], json!(42));
        assert_eq!(rp["allow_sending_without_reply"], json!(true));
        assert!(build_reply_parameters_json(ReplyTarget::none()).is_none());
        assert!(build_reply_parameters_json(ReplyTarget::default()).is_none());
    }

    #[test]
    fn truncates_utf8_persian_safely_by_char_count() {
        let persian = "سلام دنیا این یک تست طولانی است";
        let t = truncate_chars(persian, 8);
        assert_eq!(t.chars().count(), 8);
        assert_eq!(t, "سلام دنی");
        assert_eq!(truncate_chars(persian, 100), persian);
        assert_eq!(truncate_chars(persian, 0), "");
    }

    #[test]
    fn detects_reply_and_thread_errors() {
        let e1 = BotApiError::Api {
            code: 400,
            description: String::from("Bad Request: message thread not found"),
        };
        assert_eq!(is_reply_or_thread_error(&e1), (true, false));

        let e2 = BotApiError::Api {
            code: 400,
            description: String::from("Bad Request: message to be replied not found"),
        };
        assert_eq!(is_reply_or_thread_error(&e2), (false, true));
    }

    #[test]
    fn parses_bot_api_rate_limit_and_not_modified() {
        let rl = json!({"ok": false, "error_code": 429, "description": "Too Many Requests", "parameters": {"retry_after": 7}});
        assert_eq!(parse_bot_api_response(&rl), Err(BotApiError::RateLimited(7)));

        let nm = json!({"ok": false, "error_code": 400, "description": "Bad Request: message is not modified"});
        assert_eq!(parse_bot_api_response(&nm), Err(BotApiError::NotModified));
    }

    #[test]
    fn strips_media_and_rich_html_cleanly() {
        let raw = r#"<figure><img src="tg://photo?id=thumb"/></figure><h4>نتیجه</h4><table><tr><th>عنوان</th><td>آهنگ &amp; تست</td></tr></table>"#;
        let no_media = strip_media_blocks(raw);
        assert!(!no_media.contains("<img"));
        assert!(no_media.contains("<h4>نتیجه</h4>"));

        let plain = strip_rich_to_plain(raw);
        assert!(plain.contains("نتیجه"));
        assert!(plain.contains("آهنگ & تست"));
    }
}
