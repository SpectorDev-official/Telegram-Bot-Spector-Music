use std::sync::{Arc, LazyLock};

use ferogram::update::{CallbackQuery, IncomingMessage};
use regex::Regex;

use crate::bot_api::ReplyTarget;
use crate::emoji::{self, tag};
use crate::format::{html_mention, peer_to_bot_id};
use crate::markups::{Btn, pv_back_rows};
use crate::state::AppState;
use crate::telegram_helpers::{
    answer_callback, check_join_status, delete_chat_messages, fetch_single_user, safe_edit_rich,
    safe_reply_rich, safe_send_rich,
};
use crate::texts;

static HELP_CMD_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^[/]?(راهنما|help)$").expect("help cmd regex"));
static HELP_MENU_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^help_menu_(.*)\|(-?\d+)$").expect("help menu regex"));
static HELP_TEXT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^help_text_(.*)\|(-?\d+)$").expect("help text regex"));
static HELP_CLOSE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^help_close_panel\|(-?\d+)$").expect("help close regex"));

pub fn help_menu_rows(menu: &str, requester_id: i64) -> Vec<Vec<Btn>> {
    match menu {
        "media" => vec![
            vec![
                Btn::cb_icon(
                    emoji::FOLDER,
                    "فایل تلگرام",
                    format!("help_text_telegram|{requester_id}"),
                ),
                Btn::cb_icon(
                    emoji::MUSIC,
                    "ملودی",
                    format!("help_text_link|{requester_id}"),
                ),
            ],
            vec![
                Btn::cb_icon(
                    emoji::TV,
                    "یوتیوب",
                    format!("help_text_youtube|{requester_id}"),
                ),
                Btn::cb_icon(
                    emoji::VIDEO,
                    "فیلم و سریال",
                    format!("help_text_cinema|{requester_id}"),
                ),
            ],
            vec![
                Btn::cb_icon(
                    emoji::INBOX,
                    "دانلودر همه‌کاره لینک",
                    format!("help_text_downloader|{requester_id}"),
                ),
                Btn::cb_icon(
                    emoji::MIXER,
                    "پنل پلیر و تنظیم رسانه",
                    format!("help_text_playerpanel|{requester_id}"),
                ),
            ],
            vec![
                Btn::cb_icon(
                    emoji::REPEAT,
                    "حالت پخش (تکرار)",
                    format!("help_text_playmode|{requester_id}"),
                ),
                Btn::cb_icon(
                    emoji::NOTE,
                    "لیست انتظار (صف)",
                    format!("help_text_queueadd|{requester_id}"),
                ),
            ],
            vec![Btn::cb_icon(
                emoji::BACK,
                "بازگشت",
                format!("help_menu_main|{requester_id}"),
            )],
        ],
        "user" => vec![
            vec![Btn::cb_icon(
                emoji::GEAR,
                "پیکربندی",
                format!("help_text_config|{requester_id}"),
            )],
            vec![
                Btn::cb_icon(
                    emoji::STAR,
                    "معاون",
                    format!("help_text_owner|{requester_id}"),
                ),
                Btn::cb_icon(
                    emoji::SHIELD,
                    "ادمین",
                    format!("help_text_admin|{requester_id}"),
                ),
            ],
            vec![Btn::cb_icon(
                emoji::BACK,
                "بازگشت",
                format!("help_menu_main|{requester_id}"),
            )],
        ],
        "admin" => vec![
            vec![Btn::cb_icon(
                emoji::MIXER,
                "پخش و توقف",
                format!("help_text_control|{requester_id}"),
            )],
            vec![Btn::cb_icon(
                emoji::PLAY,
                "مکث و ادامه",
                format!("help_text_pauseresume|{requester_id}"),
            )],
            vec![Btn::cb_icon(
                emoji::FAST_FORWARD,
                "بعدی",
                format!("help_text_nextprev|{requester_id}"),
            )],
            vec![Btn::cb_icon(
                emoji::VOL_UP,
                "صدا و بیصدا",
                format!("help_text_mute|{requester_id}"),
            )],
            vec![Btn::cb_icon(
                emoji::USER,
                "آیدی کاربر",
                format!("help_text_userstats|{requester_id}"),
            )],
            vec![
                Btn::cb_icon(
                    emoji::CALL,
                    "مدیریت کال",
                    format!("help_text_call|{requester_id}"),
                ),
                Btn::cb_icon(
                    emoji::BOLT,
                    "آنلاینی",
                    format!("help_text_ping|{requester_id}"),
                ),
            ],
            vec![Btn::cb_icon(
                emoji::BACK,
                "بازگشت",
                format!("help_menu_main|{requester_id}"),
            )],
        ],
        "seek" => vec![
            vec![Btn::cb_icon(
                emoji::RIGHT,
                "جابجایی زمان",
                format!("help_text_seekfw|{requester_id}"),
            )],
            vec![Btn::cb_icon(
                emoji::BACK,
                "بازگشت",
                format!("help_menu_main|{requester_id}"),
            )],
        ],
        _ => vec![
            vec![Btn::cb_icon(
                emoji::MUSIC,
                "پخش رسانه و حالت آن",
                format!("help_menu_media|{requester_id}"),
            )],
            vec![Btn::cb_icon(
                emoji::MIXER,
                "پنل پلیر و تنظیم رسانه",
                format!("help_text_panelmain|{requester_id}"),
            )],
            vec![
                Btn::cb_icon(
                    emoji::WRENCH,
                    "مدیریتی",
                    format!("help_menu_admin|{requester_id}"),
                ),
                Btn::cb_icon(
                    emoji::USERS,
                    "کاربری",
                    format!("help_menu_user|{requester_id}"),
                ),
            ],
            vec![Btn::cb_icon(
                emoji::FAST_FORWARD,
                "پرش به جلو و عقب",
                format!("help_menu_seek|{requester_id}"),
            )],
            vec![Btn::cb_icon(
                emoji::CLOSE,
                "بستن منو",
                format!("help_close_panel|{requester_id}"),
            )],
        ],
    }
}

fn help_menu_html(menu: &str) -> String {
    match menu {
        "media" => format!(
            "<h3>{} راهنمای پخش رسانه و صف</h3><p>بخش مورد نظر خود را برای مشاهده دستورات فارسی و انگلیسی انتخاب کنید:</p>",
            tag(emoji::MUSIC)
        ),
        "user" => format!(
            "<h3>{} راهنمای دسترسی ها و پیکربندی</h3><p>بخش مورد نظر خود را انتخاب کنید:</p>",
            tag(emoji::USERS)
        ),
        "admin" => format!(
            "<h3>{} راهنمای کنترل های مدیریتی</h3><p>دستورات کنترل پخش، صدا، تماس و آمار گروه:</p>",
            tag(emoji::WRENCH)
        ),
        "seek" => format!(
            "<h3>{} راهنمای جابجایی در زمان</h3><p>برای مشاهده نحوه پرش به جلو و عقب کلیک کنید:</p>",
            tag(emoji::FAST_FORWARD)
        ),
        _ => format!(
            "<h3>{} راهنمای جامع ربات موزیک پلیر</h3><p>برای مشاهده راهنما و جدول دستورات، روی بخش انتخابی کلیک کنید:</p><footer>تمام بخش ها با دستورات فارسی و انگلیسی کار می کنند</footer>",
            tag(emoji::BOOK)
        ),
    }
}

pub async fn handle_message(state: &Arc<AppState>, msg: &IncomingMessage) -> bool {
    let Some(text) = msg.text().map(str::trim) else {
        return false;
    };
    if !HELP_CMD_RE.is_match(text) {
        return false;
    }
    let Some(user_id) = msg.sender_user_id() else {
        return true;
    };
    let Some(chat_id) = msg.peer_id().map(peer_to_bot_id) else {
        return true;
    };
    let reply = ReplyTarget::from_msg(msg);

    if msg.is_private() {
        safe_reply_rich(
            state,
            chat_id,
            reply,
            texts::help_text_html(),
            Some(&pv_back_rows()),
        )
        .await;
        return true;
    }
    if !msg.is_any_group() {
        return false;
    }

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

    if !check_join_status(state, Some(chat_id), user_id, reply, false, false).await {
        return true;
    }

    let rows = help_menu_rows("main", user_id);
    safe_reply_rich(state, chat_id, reply, help_menu_html("main"), Some(&rows)).await;
    true
}

pub async fn handle_callback(state: &Arc<AppState>, query: &CallbackQuery) -> bool {
    let Some(data) = query.data() else {
        return false;
    };

    if let Some(caps) = HELP_MENU_RE.captures(data) {
        let menu = &caps[1];
        let requester_id: i64 = caps[2].parse().unwrap_or(0);
        if query.user_id != requester_id {
            answer_callback(
                state,
                query,
                Some("شما دسترسی به این منو را ندارید."),
                true,
            )
            .await;
            return true;
        }
        answer_callback(state, query, None, false).await;
        if let (Some(peer), Some(msg_id)) = (&query.chat_peer, query.message_id) {
            let chat_id = peer_to_bot_id(peer);
            let rows = help_menu_rows(menu, requester_id);
            safe_edit_rich(
                state,
                chat_id,
                msg_id,
                help_menu_html(menu),
                Some(&rows),
                true,
            )
            .await;
        }
        return true;
    }

    if let Some(caps) = HELP_TEXT_RE.captures(data) {
        let topic = &caps[1];
        let requester_id: i64 = caps[2].parse().unwrap_or(0);
        if query.user_id != requester_id {
            answer_callback(
                state,
                query,
                Some("شما دسترسی به این منو را ندارید."),
                true,
            )
            .await;
            return true;
        }
        let (display_text, back_target) = resolve_help_topic(topic);
        answer_callback(state, query, None, false).await;
        if let (Some(peer), Some(msg_id)) = (&query.chat_peer, query.message_id) {
            let chat_id = peer_to_bot_id(peer);
            let rows = vec![vec![Btn::cb_icon(
                emoji::BACK,
                "بازگشت",
                format!("help_menu_{back_target}|{requester_id}"),
            )]];
            safe_edit_rich(state, chat_id, msg_id, display_text, Some(&rows), true).await;
        }
        return true;
    }

    if let Some(caps) = HELP_CLOSE_RE.captures(data) {
        let requester_id: i64 = caps[1].parse().unwrap_or(0);
        if query.user_id != requester_id {
            answer_callback(state, query, Some("شما دسترسی ندارید"), true).await;
            return true;
        }
        answer_callback(state, query, None, false).await;
        if let (Some(peer), Some(msg_id)) = (&query.chat_peer, query.message_id) {
            let chat_id = peer_to_bot_id(peer);
            delete_chat_messages(&state.bot, chat_id, &[msg_id]).await;
            let mention = match fetch_single_user(&state.bot, query.user_id.into()).await {
                Some(u) => html_mention(u.id, u.first_name.as_deref().unwrap_or("کاربر")),
                None => html_mention(query.user_id, "کاربر"),
            };
            let _ = safe_send_rich(
                state,
                chat_id,
                format!("<i>منوی راهنما توسط {mention} بسته شد.</i>"),
                None,
            )
            .await;
        }
        return true;
    }

    false
}

pub(crate) fn resolve_help_topic(topic: &str) -> (String, &'static str) {
    match topic {
        "telegram" => (texts::text_telegram_html(), "media"),
        "link" => (texts::text_melody_html(), "media"),
        "youtube" => (texts::text_youtube_html(), "media"),
        "owner" => (texts::text_deputy_html(), "user"),
        "admin" => (texts::text_user_admin_html(), "user"),
        "config" => (texts::text_config_html(), "user"),
        "control" => (texts::text_control_html(), "admin"),
        "pauseresume" => (texts::text_pause_resume_html(), "admin"),
        "nextprev" => (texts::text_next_html(), "admin"),
        "mute" => (texts::text_mute_html(), "admin"),
        "userstats" => (texts::text_user_stats_html(), "admin"),
        "call" => (texts::text_call_html(), "admin"),
        "ping" => (texts::text_ping_html(), "admin"),
        "playmode" => (texts::text_play_mode_html(), "media"),
        "queueadd" => (texts::text_queue_mode_html(), "media"),
        "cinema" => (texts::text_cinema_html(), "media"),
        "downloader" => (texts::text_downloader_html(), "media"),
        "playerpanel" => (texts::text_player_panel_html(), "media"),
        "panelmain" => (texts::text_player_panel_html(), "main"),
        "seekfw" | "seekrw" => (texts::text_seek_html(), "seek"),
        _ => (String::from("<p>متن این بخش هنوز تنظیم نشده است.</p>"), "main"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn help_menus_expose_player_panel_and_resolve_every_topic() {
        let uid = 4242_i64;
        for menu in ["main", "media", "admin", "user", "seek"] {
            let rows = help_menu_rows(menu, uid);
            for row in rows {
                for btn in row {
                    if let Btn::Callback { data: cb, .. } = &btn
                        && let Some(caps) = HELP_TEXT_RE.captures(cb)
                    {
                        let (html, back) = resolve_help_topic(&caps[1]);
                        assert!(
                            !html.contains("هنوز تنظیم نشده"),
                            "unresolved help topic {} from menu {}",
                            &caps[1],
                            menu
                        );
                        assert!(matches!(
                            back,
                            "main" | "media" | "admin" | "user" | "seek"
                        ));
                    }
                }
            }
        }

        let main_callbacks: Vec<String> = help_menu_rows("main", uid)
            .into_iter()
            .flatten()
            .filter_map(|b| match b {
                Btn::Callback { data, .. } => Some(data),
                _ => None,
            })
            .collect();
        assert!(main_callbacks.contains(&format!("help_text_panelmain|{uid}")));

        let media_callbacks: Vec<String> = help_menu_rows("media", uid)
            .into_iter()
            .flatten()
            .filter_map(|b| match b {
                Btn::Callback { data, .. } => Some(data),
                _ => None,
            })
            .collect();
        assert!(media_callbacks.contains(&format!("help_text_playerpanel|{uid}")));
    }
}
