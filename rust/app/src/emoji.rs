use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::Value;

use crate::bot_api;
use crate::state::AppState;
use crate::telegram_helpers::fetch_single_user;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TgIcon {
    pub id: &'static str,
    pub fallback: &'static str,
}

impl TgIcon {
    pub const fn new(id: &'static str, fallback: &'static str) -> Self {
        Self { id, fallback }
    }

    pub fn html(self) -> String {
        render_icon(self, premium_emojis_enabled())
    }
}

static PREMIUM_EMOJIS_ACTIVE: AtomicBool = AtomicBool::new(true);

pub fn premium_emojis_enabled() -> bool {
    PREMIUM_EMOJIS_ACTIVE.load(Ordering::Relaxed)
}

pub fn set_premium_emojis_enabled(enabled: bool) {
    PREMIUM_EMOJIS_ACTIVE.store(enabled, Ordering::Relaxed);
}

pub fn render_icon(icon: TgIcon, use_premium: bool) -> String {
    if use_premium {
        format!(
            "<tg-emoji emoji-id=\"{}\">{}</tg-emoji>",
            icon.id, icon.fallback
        )
    } else {
        icon.fallback.to_string()
    }
}

pub fn tag(icon: TgIcon) -> String {
    icon.html()
}

/// Checks Telegram's custom-emoji eligibility rules:
/// custom emojis are allowed when the bot has additional Fragment usernames
/// OR when the bot owner has an active Telegram Premium subscription.
pub async fn refresh_owner_premium_status(state: &AppState) -> bool {
    if let Ok(bot_full) = bot_api::get_me_bot_info(&state.http, &state.config.bot_token).await
        && bot_full
            .get("active_usernames")
            .and_then(Value::as_array)
            .is_some_and(|arr| arr.len() > 1)
    {
        set_premium_emojis_enabled(true);
        return true;
    }

    let owner_id = state.config.sudo_id;
    let mut resolved_owner = fetch_single_user(&state.bot, owner_id.into()).await;
    if resolved_owner.is_none() {
        resolved_owner = fetch_single_user(&state.assistant, owner_id.into()).await;
    }

    let enabled = if let Some(owner) = resolved_owner {
        owner.premium
    } else {
        bot_api::chat_has_premium_signals(&state.http, &state.config.bot_token, owner_id).await
    };

    set_premium_emojis_enabled(enabled);
    enabled
}

/// Strips `<tg-emoji ...>FALLBACK</tg-emoji>` tags while keeping their inner Unicode fallback emoji,
/// and converts `<img src="tg://emoji?id=..." alt="ALT"/>` into `ALT`.
pub fn strip_tg_emoji_tags(html: &str) -> String {
    let mut out = html.to_string();
    while let Some(start) = out.find("<tg-emoji") {
        let Some(open_end_rel) = out[start..].find('>') else {
            break;
        };
        let open_end = start + open_end_rel + 1;
        if let Some(close_rel) = out[open_end..].find("</tg-emoji>") {
            let inner = out[open_end..open_end + close_rel].to_string();
            out.replace_range(start..open_end + close_rel + "</tg-emoji>".len(), &inner);
        } else {
            out.replace_range(start..open_end, "");
        }
    }
    while let Some(start) = out.find("<img ") {
        let Some(end_rel) = out[start..].find('>') else {
            break;
        };
        let tag_str = &out[start..start + end_rel + 1];
        if !tag_str.contains("tg://emoji?") {
            break;
        }
        let alt = extract_attr_value(tag_str, "alt").unwrap_or_default();
        out.replace_range(start..start + end_rel + 1, &alt);
    }
    out
}

fn extract_attr_value(tag_str: &str, attr: &str) -> Option<String> {
    let needle_dq = format!("{attr}=\"");
    if let Some(p) = tag_str.find(&needle_dq) {
        let rest = &tag_str[p + needle_dq.len()..];
        if let Some(q) = rest.find('"') {
            return Some(rest[..q].to_string());
        }
    }
    let needle_sq = format!("{attr}='");
    if let Some(p) = tag_str.find(&needle_sq) {
        let rest = &tag_str[p + needle_sq.len()..];
        if let Some(q) = rest.find('\'') {
            return Some(rest[..q].to_string());
        }
    }
    None
}

// Verified custom_emoji_id entries from https://t.me/addemoji/tgiosicons
pub const PLANE: TgIcon = TgIcon::new("6028346797368283073", "✈️");
pub const STAR: TgIcon = TgIcon::new("6030425896546996257", "⭐️");
pub const STAR_GLOW: TgIcon = TgIcon::new("5805331990618053402", "🌟");
pub const SPARKLES: TgIcon = TgIcon::new("5890925363067886150", "✨");
pub const DIAMOND: TgIcon = TgIcon::new("5776023601941582822", "💎");
pub const DESKTOP: TgIcon = TgIcon::new("5942734685976138521", "🖥");
pub const GEAR: TgIcon = TgIcon::new("5904258298764334001", "⚙️");
pub const MIXER: TgIcon = TgIcon::new("5776424837786374634", "🎛");
pub const NOTE: TgIcon = TgIcon::new("5920046907782074235", "📝");
pub const LEFT: TgIcon = TgIcon::new("5960671702059848143", "⬅️");
pub const REPEAT: TgIcon = TgIcon::new("6030657343744644592", "🔁");
pub const FAST_FORWARD: TgIcon = TgIcon::new("5938437708635443119", "⏫");
pub const EDIT: TgIcon = TgIcon::new("6039779802741739617", "✏️");
pub const CLOSE: TgIcon = TgIcon::new("6030757850274336631", "❌");
pub const CLIP: TgIcon = TgIcon::new("6039451237743595514", "📎");
pub const WRENCH: TgIcon = TgIcon::new("5962952497197748583", "🔧");
pub const DOOR: TgIcon = TgIcon::new("6035130900075777681", "🚪");
pub const SEARCH: TgIcon = TgIcon::new("6032850693348399258", "🔎");
pub const BACK: TgIcon = TgIcon::new("5895507195524550741", "↩️");
pub const RIGHT: TgIcon = TgIcon::new("5895383238473421210", "➡️");
pub const TV: TgIcon = TgIcon::new("6039391078136681499", "📺");
pub const LINK: TgIcon = TgIcon::new("6028171274939797252", "🔗");
pub const ADD: TgIcon = TgIcon::new("6032924188828767321", "➕");
pub const INFO: TgIcon = TgIcon::new("6028435952299413210", "ℹ");
#[allow(dead_code)]
pub const QUESTION: TgIcon = TgIcon::new("6030848053177486888", "❓");
pub const WARN: TgIcon = TgIcon::new("6030563507299160824", "❗️");
pub const PLAY: TgIcon = TgIcon::new("5773626993010546707", "▶️");
pub const CHECK: TgIcon = TgIcon::new("6030839471832829491", "✅");
pub const UP: TgIcon = TgIcon::new("6028205772117118673", "⬆️");
#[allow(dead_code)]
pub const UNLOCK: TgIcon = TgIcon::new("6037496202990194718", "🔓");
pub const LOCK: TgIcon = TgIcon::new("6037249452824072506", "🔒");
pub const PHOTO: TgIcon = TgIcon::new("6030466823290360017", "🖼");
pub const BOT: TgIcon = TgIcon::new("6030400221232501136", "🤖");
pub const FOLDER: TgIcon = TgIcon::new("6037475557082403885", "📁");
#[allow(dead_code)]
pub const DOC: TgIcon = TgIcon::new("6034969813032374911", "📄");
pub const TRASH: TgIcon = TgIcon::new("6039522349517115015", "🗑");
pub const MUSIC: TgIcon = TgIcon::new("6037364759811068375", "🎶");
pub const DOWN: TgIcon = TgIcon::new("6037157012242960559", "⬇️");
pub const SHIELD: TgIcon = TgIcon::new("6030537007350944596", "🛡");
pub const INBOX: TgIcon = TgIcon::new("6041730074376410123", "📥");
pub const CHANNEL: TgIcon = TgIcon::new("6021418126061605425", "📢");
#[allow(dead_code)]
pub const BROADCAST: TgIcon = TgIcon::new("6039450962865688331", "📣");
pub const VOL_UP: TgIcon = TgIcon::new("6039454987250044861", "🔊");
pub const MUTE: TgIcon = TgIcon::new("6039505337151655702", "🔇");
pub const VOL_DOWN: TgIcon = TgIcon::new("6039853100653612987", "🔈");
pub const VIDEO: TgIcon = TgIcon::new("5944777041709633960", "🎞");
pub const BOOK: TgIcon = TgIcon::new("6037286673010660132", "📖");
#[allow(dead_code)]
pub const CLOCK: TgIcon = TgIcon::new("5850317551090800862", "⏰");
pub const MIC: TgIcon = TgIcon::new("6030467682283818947", "🎙");
pub const CALL: TgIcon = TgIcon::new("6039605143601680423", "📞");
pub const CHAT: TgIcon = TgIcon::new("6030784887093464891", "💬");
pub const BULB: TgIcon = TgIcon::new("5891120964468480450", "💡");
pub const USER: TgIcon = TgIcon::new("6032994772321309200", "👤");
pub const USERS: TgIcon = TgIcon::new("6032609071373226027", "👥");
pub const BAN: TgIcon = TgIcon::new("5938215362473496448", "🚫");
pub const REPLAY: TgIcon = TgIcon::new("5769248574499983619", "🔄");
pub const NUM: TgIcon = TgIcon::new("5924498929147189381", "#️⃣");
pub const PIN: TgIcon = TgIcon::new("6043896193887506430", "📌");
pub const PAUSE: TgIcon = TgIcon::new("5776428312414917091", "⏸");
pub const CHART: TgIcon = TgIcon::new("5936143551854285132", "📊");
pub const GLOBE: TgIcon = TgIcon::new("5776233299424843260", "🌐");
pub const TIMER: TgIcon = TgIcon::new("5891211339170326418", "⌛️");
pub const STOP: TgIcon = TgIcon::new("5771652845652677093", "⏹");
pub const CROWN: TgIcon = TgIcon::new("5805553606635559688", "👑");
#[allow(dead_code)]
pub const PUZZLE: TgIcon = TgIcon::new("5837069325034331827", "🧩");
pub const TAG: TgIcon = TgIcon::new("5935831909027290613", "🔖");
pub const BOLT: TgIcon = TgIcon::new("5936088245560419529", "⚡️");
pub const PACKAGE: TgIcon = TgIcon::new("5778672437122045013", "📦");
pub const MASK: TgIcon = TgIcon::new("6032625495328165724", "🎭");
pub const CAMERA: TgIcon = TgIcon::new("5886579539064132088", "🎥");
#[allow(dead_code)]
pub const MIC_STAGE: TgIcon = TgIcon::new("6030722571412967168", "🎤");
pub const OUTBOX: TgIcon = TgIcon::new("6039573425268201570", "📤");
pub const CLOUD: TgIcon = TgIcon::new("6028115612163641653", "☁");
#[allow(dead_code)]
pub const ALARM: TgIcon = TgIcon::new("6037268453759389862", "⏲️");
#[allow(dead_code)]
pub const BELL: TgIcon = TgIcon::new("6039486778597970865", "🔔");
pub const TARGET: TgIcon = TgIcon::new("6032949275732742941", "🎯");
#[allow(dead_code)]
pub const REFRESH: TgIcon = TgIcon::new("5767310088255576068", "🔃");
#[allow(dead_code)]
pub const DIGIT_1: TgIcon = TgIcon::new("5794164805065514131", "1️⃣");
#[allow(dead_code)]
pub const DIGIT_2: TgIcon = TgIcon::new("5794085322400733645", "2️⃣");
#[allow(dead_code)]
pub const DIGIT_3: TgIcon = TgIcon::new("5794280000383358988", "3️⃣");
#[allow(dead_code)]
pub const DIGIT_4: TgIcon = TgIcon::new("5794241397217304511", "4️⃣");
#[allow(dead_code)]
pub const DIGIT_5: TgIcon = TgIcon::new("5793985348446984682", "5️⃣");
#[allow(dead_code)]
pub const DIGIT_6: TgIcon = TgIcon::new("5794324702402976226", "6️⃣");
#[allow(dead_code)]
pub const DIGIT_7: TgIcon = TgIcon::new("5793942849745591465", "7️⃣");
#[allow(dead_code)]
pub const DIGIT_8: TgIcon = TgIcon::new("5793926687783655907", "8️⃣");
#[allow(dead_code)]
pub const DIGIT_9: TgIcon = TgIcon::new("5793979472931723221", "9️⃣");

#[allow(dead_code)]
pub const fn digit_icon(n: u8) -> TgIcon {
    match n {
        1 => DIGIT_1,
        2 => DIGIT_2,
        3 => DIGIT_3,
        4 => DIGIT_4,
        5 => DIGIT_5,
        6 => DIGIT_6,
        7 => DIGIT_7,
        8 => DIGIT_8,
        9 => DIGIT_9,
        _ => NUM,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_custom_emoji_and_strips_cleanly() {
        let html = render_icon(MUSIC, true);
        assert_eq!(
            html,
            "<tg-emoji emoji-id=\"6037364759811068375\">🎶</tg-emoji>"
        );
        assert_eq!(render_icon(MUSIC, false), "🎶");

        let full = format!("<h4>{html} تست</h4><p>{}</p>", render_icon(CHECK, true));
        assert_eq!(strip_tg_emoji_tags(&full), "<h4>🎶 تست</h4><p>✅</p>");
    }
}
