use std::sync::{Arc, LazyLock};
use std::time::Duration;

use ferogram::{
    ForwardOptions, InputMessage, tl,
    update::{CallbackQuery, IncomingMessage},
};
use regex::Regex;

use crate::bot_api::{self, ReplyTarget};
use crate::emoji::{self, tag};
use crate::format::{
    escape_html, format_bytes_compact, friendly_error, html_mention, peer_to_bot_id,
};
use crate::markups::Btn;
use crate::state::{AppState, OwnerInputState, PanelMeta};
use crate::telegram_helpers::{
    answer_callback, delete_chat_messages, fetch_single_user, flood_wait_secs, get_chat_basic_info,
    safe_edit_rich, safe_reply_rich, safe_send_rich, user_display_mention,
};
use crate::texts;

static OWNER_PANEL_REGEX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(owner_.*|cache_.*|back_to_owner_panel|ask_limit_num|toggle_.*|close_panel|reopen_owner_panel|add_fsub_channel|del_fsub_channel|view_fsub_.*|remove_fsub_.*|edit_fsub_.*|get_active_list_file|get_kicked_list_file|ask_min_member|toggle_mod_.*|broadcast_.*|cancel_input_.*|add_sudo_btn|del_sudo_btn|remove_sudo_list_.*|view_sudo_.*|sudo_panel_home|report_to_owner|remove_owner_list_.*|add_owner_btn|del_owner_btn|promote_to_owner_.*|owner_vicelist|owner_addvice|add_vice_btn|remove_vice_list_.*|promote_to_vice_.*)$",
    )
    .unwrap()
});

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PanelRoleRequired {
    God,
    Owner,
    Vice,
    Sudo,
}

fn required_panel_role(data: &str) -> Option<PanelRoleRequired> {
    if matches!(
        data,
        "owner_addowner" | "owner_ownerlist" | "add_owner_btn" | "del_owner_btn" | "cancel_input_owner"
    ) || data.starts_with("remove_owner_list_")
        || data.starts_with("promote_to_owner_")
    {
        return Some(PanelRoleRequired::God);
    }

    if matches!(
        data,
        "owner_helpers"
            | "owner_limit"
            | "ask_limit_num"
            | "cancel_input_limit"
            | "toggle_limit_active"
            | "toggle_auto_leave"
            | "owner_fsub"
            | "toggle_fsub_active"
            | "add_fsub_channel"
            | "del_fsub_channel"
            | "cancel_input_fsub"
            | "owner_addvice"
            | "owner_vicelist"
            | "add_vice_btn"
            | "del_vice_btn"
            | "cancel_input_vice"
    ) || data.starts_with("view_fsub_")
        || data.starts_with("remove_fsub_")
        || data.starts_with("edit_fsub_")
        || data.starts_with("remove_vice_list_")
        || data.starts_with("promote_to_vice_")
    {
        return Some(PanelRoleRequired::Owner);
    }

    if matches!(
        data,
        "owner_settings"
            | "ask_min_member"
            | "cancel_input_min_mem"
            | "toggle_mod_yt"
            | "toggle_mod_mz"
            | "toggle_mod_md"
            | "toggle_mod_cinema"
            | "owner_sudo"
            | "add_sudo_btn"
            | "del_sudo_btn"
            | "cancel_input_sudo"
            | "toggle_sudo_system"
            | "back_to_owner_panel"
    ) || data.starts_with("remove_sudo_list_")
    {
        return Some(PanelRoleRequired::Vice);
    }

    if matches!(
        data,
        "owner_stats"
            | "owner_cache"
            | "cache_set_btn"
            | "cache_test_btn"
            | "cache_clear_btn"
            | "cache_clear_confirm"
            | "cache_reset_env_btn"
            | "cache_disable_btn"
            | "cancel_input_cache"
            | "owner_broadcast"
            | "broadcast_msg_pv"
            | "broadcast_msg_group"
            | "broadcast_fwd_pv"
            | "broadcast_fwd_group"
            | "cancel_input_broadcast"
            | "owner_sudolist"
            | "get_active_list_file"
            | "get_kicked_list_file"
            | "owner_help"
            | "close_panel"
            | "reopen_owner_panel"
            | "sudo_panel_home"
            | "report_to_owner"
            | "cancel_input_report"
    ) || data.starts_with("view_sudo_")
    {
        return Some(PanelRoleRequired::Sudo);
    }

    None
}

static ADD_OWNER_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^افزودن مالک(?:\s+(@\w+|\d+))?$").unwrap());
static REM_OWNER_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(حذف مالک|عزل مالک)(?:\s+(@\w+|\d+))?$").unwrap());
static ADD_VICE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^افزودن معاون(?:\s+(@\w+|\d+))?$").unwrap());
static REM_VICE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(حذف معاون|عزل معاون)(?:\s+(@\w+|\d+))?$").unwrap());
static ADD_SUDO_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^افزودن سودو(?:\s+(@\w+|\d+))?$").unwrap());
static REM_SUDO_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^حذف سودو(?:\s+(@\w+|\d+))?$").unwrap());
static AZL_SUDO_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^عزل سودو(?:\s+(@\w+|\d+))?$").unwrap());
static TOGGLE_MOD_TXT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(یوتیوب|ملودی|موزیکدل|سینما) (روشن|خاموش)$").unwrap());
static TOGGLE_FSUB_TXT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^وضعیت جوین (روشن|خاموش)$").unwrap());
static SET_LIMIT_TXT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^محدودیت (\d+)$").unwrap());
static TOGGLE_LIMIT_TXT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^محدودیت نصب (روشن|خاموش)$").unwrap());
static TOGGLE_LEAVE_TXT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^خروج خودکار (روشن|خاموش)$").unwrap());
static SET_CACHE_TXT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:تنظیم کانال کش|کانال کش)(?:\s+(.+))?$").unwrap());

pub fn is_god(state: &AppState, user_id: i64) -> bool {
    user_id == state.config.sudo_id
}

pub async fn is_owner(state: &AppState, user_id: i64) -> bool {
    if is_god(state, user_id) {
        return true;
    }
    state
        .db
        .get_id_list("owners", "owner_ids")
        .await
        .is_ok_and(|list| list.contains(&user_id))
}

pub async fn is_vice(state: &AppState, user_id: i64) -> bool {
    if is_owner(state, user_id).await {
        return true;
    }
    state
        .db
        .get_id_list("vices", "vice_ids")
        .await
        .is_ok_and(|list| list.contains(&user_id))
}

pub async fn is_sudo(state: &AppState, user_id: i64) -> bool {
    if is_vice(state, user_id).await {
        return true;
    }
    if !state.db.is_sudo_system_active().await.unwrap_or(true) {
        return false;
    }
    state
        .db
        .get_id_list("sudoers", "sudo_ids")
        .await
        .is_ok_and(|list| list.contains(&user_id))
}

async fn owner_keyboard(state: &AppState, user_id: i64) -> Vec<Vec<Btn>> {
    let mut rows = vec![vec![Btn::cb_icon(emoji::CHART, "آمار ربات", "owner_stats")]];
    if is_owner(state, user_id).await {
        rows.push(vec![
            Btn::cb_icon(emoji::BOT, "مدیریت هلپرها", "owner_helpers"),
            Btn::cb_icon(emoji::LOCK, "جوین اجباری", "owner_fsub"),
        ]);
        rows.push(vec![Btn::cb_icon(emoji::NUM, "محدودیت نصب", "owner_limit")]);
    }
    rows.push(vec![
        Btn::cb_icon(emoji::GEAR, "تنظیمات", "owner_settings"),
        Btn::cb_icon(emoji::CHANNEL, "پیام همگانی", "owner_broadcast"),
    ]);
    rows.push(vec![Btn::cb_icon(
        emoji::PACKAGE,
        "کانال کش مدیا",
        "owner_cache",
    )]);
    rows.push(vec![
        Btn::cb_icon(emoji::WRENCH, "مدیریت سودو", "owner_sudo"),
        Btn::cb_icon(emoji::NOTE, "لیست سودو", "owner_sudolist"),
    ]);
    if is_god(state, user_id) {
        rows.push(vec![
            Btn::cb_icon(emoji::CROWN, "لیست مالک", "owner_ownerlist"),
            Btn::cb_icon(emoji::ADD, "افزودن مالک", "owner_addowner"),
        ]);
    } else if is_owner(state, user_id).await {
        rows.push(vec![
            Btn::cb_icon(emoji::STAR, "لیست معاون", "owner_vicelist"),
            Btn::cb_icon(emoji::ADD, "افزودن معاون", "owner_addvice"),
        ]);
    }
    rows.push(vec![Btn::cb_icon(emoji::BOOK, "راهنما", "owner_help")]);
    rows.push(vec![Btn::cb_icon(emoji::CLOSE, "بستن پنل", "close_panel")]);
    rows
}

fn sudo_keyboard() -> Vec<Vec<Btn>> {
    vec![
        vec![Btn::cb_icon(emoji::CHART, "آمار ربات", "owner_stats")],
        vec![
            Btn::cb_icon(emoji::FOLDER, "نصب های فعال", "get_active_list_file"),
            Btn::cb_icon(emoji::CHANNEL, "پیام همگانی", "owner_broadcast"),
        ],
        vec![Btn::cb_icon(
            emoji::PACKAGE,
            "کانال کش مدیا",
            "owner_cache",
        )],
        vec![
            Btn::cb_icon(emoji::NOTE, "لیست سودوها", "owner_sudolist"),
            Btn::cb_icon(emoji::BOOK, "راهنما", "owner_help"),
        ],
        vec![Btn::cb_icon(
            emoji::INBOX,
            "گزارش به مالک مجموعه",
            "report_to_owner",
        )],
        vec![Btn::cb_icon(emoji::CLOSE, "بستن پنل", "close_panel")],
    ]
}

async fn owner_welcome_html(state: &AppState, user_id: i64) -> String {
    texts::owner_welcome_html(is_owner(state, user_id).await)
}

async fn limit_panel_data(state: &AppState) -> (String, Vec<Vec<Btn>>) {
    let settings = state.db.get_install_settings().await.unwrap_or_default();
    let current_installs = state.db.count_groups().await.unwrap_or(0);
    let status_text = if settings.limit_active {
        format!("فعال {}", tag(emoji::CHECK))
    } else {
        format!("غیرفعال {}", tag(emoji::CLOSE))
    };
    let leave_text = if settings.auto_leave {
        format!("فعال {}", tag(emoji::CHECK))
    } else {
        format!("غیرفعال {}", tag(emoji::CLOSE))
    };
    let num_icon = tag(emoji::NUM);
    let html = format!(
        r#"<h3>{num_icon} مدیریت محدودیت تعداد نصب</h3>
<table bordered striped compact>
<tr><th>تنظیم</th><th>وضعیت / مقدار</th></tr>
<tr><td><b>سقف مجاز نصب</b></td><td><code>{}</code> گروه</td></tr>
<tr><td><b>نصب فعلی</b></td><td><code>{}</code> گروه</td></tr>
<tr><td><b>وضعیت محدودیت</b></td><td>{status_text}</td></tr>
<tr><td><b>خروج خودکار</b></td><td>{leave_text}</td></tr>
</table>
<footer>تنظیمات پس از هر تغییر بلافاصله ذخیره می شوند</footer>"#,
        settings.limit_count, current_installs
    );
    let btn_limit = if settings.limit_active {
        Btn::cb_icon(emoji::CHECK, "محدودیت نصب فعال", "toggle_limit_active")
    } else {
        Btn::cb_icon(emoji::CLOSE, "محدودیت نصب غیرفعال", "toggle_limit_active")
    };
    let btn_leave = if settings.auto_leave {
        Btn::cb_icon(emoji::CHECK, "خروج خودکار فعال", "toggle_auto_leave")
    } else {
        Btn::cb_icon(emoji::CLOSE, "خروج خودکار غیرفعال", "toggle_auto_leave")
    };
    let rows = vec![
        vec![Btn::cb_icon(emoji::NUM, "تعیین سقف نصب", "ask_limit_num")],
        vec![btn_limit],
        vec![btn_leave],
        vec![Btn::cb_icon(emoji::BACK, "بازگشت", "back_to_owner_panel")],
    ];
    (html, rows)
}

async fn fsub_panel_data(state: &AppState) -> (String, Vec<Vec<Btn>>) {
    let settings = state.db.get_fsub_settings().await.unwrap_or_default();
    let status_text = if settings.is_active {
        format!("فعال {}", tag(emoji::CHECK))
    } else {
        format!("غیرفعال {}", tag(emoji::CLOSE))
    };
    let count = settings.channels.len();
    let ch_icon = tag(emoji::CHANNEL);
    let list_html = if count == 0 {
        String::from("<p><i>لیست کانال ها خالی است.</i></p>")
    } else {
        let items: String = settings
            .channels
            .iter()
            .map(|c| format!("<li><b>{}</b> (<code>{}</code>)</li>", escape_html(&c.title), c.chat_id))
            .collect();
        format!("<h4>{ch_icon} کانال های ثبت شده</h4><ol>{items}</ol>")
    };
    let lock = tag(emoji::LOCK);
    let html = format!(
        r#"<h3>{lock} مدیریت جوین اجباری</h3>
<table bordered compact>
<tr><th>وضعیت سیستم</th><td>{status_text}</td></tr>
<tr><th>تعداد کانال ها</th><td><code>{count}</code></td></tr>
</table>
{list_html}
<footer>کاربران تا زمان عضویت در کانال ها امکان استفاده ندارند</footer>"#
    );
    let btn_status = if settings.is_active {
        Btn::cb_icon(emoji::CHECK, "وضعیت جوین روشن", "toggle_fsub_active")
    } else {
        Btn::cb_icon(emoji::CLOSE, "وضعیت جوین خاموش", "toggle_fsub_active")
    };
    let rows = vec![
        vec![btn_status],
        vec![
            Btn::cb_icon(emoji::ADD, "افزودن جوین", "add_fsub_channel"),
            Btn::cb_icon(emoji::TRASH, "حذف و مدیریت", "del_fsub_channel"),
        ],
        vec![Btn::cb_icon(emoji::BACK, "بازگشت", "back_to_owner_panel")],
    ];
    (html, rows)
}

async fn settings_panel_data(state: &AppState) -> (String, Vec<Vec<Btn>>) {
    let m = state.db.get_module_settings().await.unwrap_or_default();
    let min_limit = state.db.get_min_member_limit().await.unwrap_or(0);
    let state_word = |v: bool| {
        if v {
            format!("فعال {}", tag(emoji::CHECK))
        } else {
            format!("غیرفعال {}", tag(emoji::CLOSE))
        }
    };
    let gear = tag(emoji::GEAR);
    let html = format!(
        r#"<h3>{gear} تنظیمات اصلی و ماژول های پخش</h3>
<table bordered striped compact>
<tr><th>بخش</th><th>وضعیت</th></tr>
<tr><td><b>حداقل ممبر نصب</b></td><td><code>{min_limit}</code> نفر</td></tr>
<tr><td><b>پخش یوتیوب</b></td><td>{}</td></tr>
<tr><td><b>پخش ملودی</b></td><td>{}</td></tr>
<tr><td><b>جستجوی سریع موزیک</b></td><td>{}</td></tr>
<tr><td><b>سینما (فیلم و سریال)</b></td><td>{}</td></tr>
</table>
<footer>عدد صفر برای حداقل ممبر به معنای بدون محدودیت است</footer>"#,
        state_word(m.yt),
        state_word(m.mz),
        state_word(m.md),
        state_word(m.cinema)
    );
    let btn_yt = if m.yt {
        Btn::cb_icon(emoji::CHECK, "پخش یوتیوب فعال", "toggle_mod_yt")
    } else {
        Btn::cb_icon(emoji::CLOSE, "پخش یوتیوب غیرفعال", "toggle_mod_yt")
    };
    let btn_mz = if m.mz {
        Btn::cb_icon(emoji::CHECK, "پخش ملودی فعال", "toggle_mod_mz")
    } else {
        Btn::cb_icon(emoji::CLOSE, "پخش ملودی غیرفعال", "toggle_mod_mz")
    };
    let btn_md = if m.md {
        Btn::cb_icon(emoji::CHECK, "پخش موزیکدل فعال", "toggle_mod_md")
    } else {
        Btn::cb_icon(emoji::CLOSE, "پخش موزیکدل غیرفعال", "toggle_mod_md")
    };
    let btn_cinema = if m.cinema {
        Btn::cb_icon(emoji::CHECK, "سینما (فیلم و سریال) فعال", "toggle_mod_cinema")
    } else {
        Btn::cb_icon(emoji::CLOSE, "سینما (فیلم و سریال) غیرفعال", "toggle_mod_cinema")
    };
    let rows = vec![
        vec![Btn::cb_icon(
            emoji::USERS,
            "محدودیت نصب ممبر",
            "ask_min_member",
        )],
        vec![btn_yt],
        vec![btn_mz],
        vec![btn_md],
        vec![btn_cinema],
        vec![Btn::cb_icon(emoji::BACK, "بازگشت", "back_to_owner_panel")],
    ];
    (html, rows)
}

async fn sudo_manage_data(state: &AppState) -> (String, Vec<Vec<Btn>>) {
    let sudoers = state
        .db
        .get_id_list("sudoers", "sudo_ids")
        .await
        .unwrap_or_default();
    let is_active = state.db.is_sudo_system_active().await.unwrap_or(true);
    let status_text = if is_active {
        format!("فعال {}", tag(emoji::CHECK))
    } else {
        format!("غیرفعال {}", tag(emoji::CLOSE))
    };
    let wrench = tag(emoji::WRENCH);
    let html = format!(
        r#"<h3>{wrench} مدیریت سودوهای ربات</h3>
<table bordered compact>
<tr><th>وضعیت سیستم سودو</th><td>{status_text}</td></tr>
<tr><th>تعداد سودوها</th><td><code>{}</code> نفر</td></tr>
</table>"#,
        sudoers.len()
    );
    let btn_status = if is_active {
        Btn::cb_icon(emoji::CHECK, "سیستم سودو فعال", "toggle_sudo_system")
    } else {
        Btn::cb_icon(emoji::CLOSE, "سیستم سودو غیرفعال", "toggle_sudo_system")
    };
    let rows = vec![
        vec![
            Btn::cb_icon(emoji::ADD, "افزودن سودو", "add_sudo_btn"),
            Btn::cb_icon(emoji::TRASH, "حذف سودو", "del_sudo_btn"),
        ],
        vec![btn_status],
        vec![Btn::cb_icon(emoji::BACK, "بازگشت", "back_to_owner_panel")],
    ];
    (html, rows)
}

async fn track_panel_message(
    state: &AppState,
    chat_id: i64,
    msg_id: i32,
    owner_uid: i64,
    reply: ReplyTarget,
) {
    let mut map = state.panel_requesters.write().await;
    if map.len() > 2048 {
        map.clear();
    }
    map.insert(
        (chat_id, msg_id),
        PanelMeta {
            owner_id: owner_uid,
            reply,
        },
    );
}

async fn get_panel_reply(state: &AppState, chat_id: i64, msg_id: i32) -> ReplyTarget {
    if msg_id == 0 {
        return ReplyTarget::default();
    }
    state
        .panel_requesters
        .read()
        .await
        .get(&(chat_id, msg_id))
        .map(|m| m.reply)
        .unwrap_or_default()
}

async fn replace_panel_msg(
    state: &Arc<AppState>,
    chat_id: i64,
    old_msg_id: i32,
    user_id: i64,
    html: &str,
    rows: &[Vec<Btn>],
) {
    let stored_reply = get_panel_reply(state, chat_id, old_msg_id).await;
    if old_msg_id != 0 {
        delete_chat_messages(&state.bot, chat_id, &[old_msg_id]).await;
    }
    if let Some(mid) = safe_reply_rich(state, chat_id, stored_reply, html, Some(rows)).await {
        track_panel_message(state, chat_id, mid, user_id, stored_reply).await;
    }
}

pub async fn handle_input_state_if_waiting(state: &Arc<AppState>, msg: &IncomingMessage) -> bool {
    let Some(user_id) = msg.sender_user_id() else {
        return false;
    };
    let waiting = { state.owner_input_states.read().await.get(&user_id).cloned() };
    let Some(st) = waiting else {
        return false;
    };
    let Some(chat_id) = msg.peer_id().map(peer_to_bot_id) else {
        return false;
    };
    let msg_reply = ReplyTarget::from_msg(msg);

    match st {
        OwnerInputState::ReportToOwner => {
            let Some(report_text) = msg.text() else {
                return false;
            };
            state.owner_input_states.write().await.remove(&user_id);
            let mention = match fetch_single_user(&state.bot, user_id.into()).await {
                Some(u) => user_display_mention(&u),
                None => html_mention(user_id, "کاربر"),
            };
            let report_html = texts::report_to_owner_html(&mention, user_id, report_text);
            let ok = safe_send_rich(state, state.config.sudo_id, report_html, None)
                .await
                .is_some();
            if ok {
                if let Some(mid) = safe_reply_rich(
                    state,
                    chat_id,
                    msg_reply,
                    format!(
                        "<h4>{} ارسال گزارش</h4><p>گزارش شما با موفقیت برای مالک ارسال شد.</p>",
                        tag(emoji::CHECK)
                    ),
                    None,
                )
                .await
                {
                    let state_bg = state.clone();
                    tokio::spawn(async move {
                        tokio::time::sleep(Duration::from_secs(3)).await;
                        delete_chat_messages(&state_bg.bot, chat_id, &[mid]).await;
                    });
                }
            } else {
                safe_reply_rich(
                    state,
                    chat_id,
                    msg_reply,
                    format!(
                        "<h4>{} خطا در ارسال گزارش</h4><p>امکان ارسال پیام به مالک وجود نداشت.</p>",
                        tag(emoji::CLOSE)
                    ),
                    None,
                )
                .await;
            }
            if let Some(panel_id) = safe_reply_rich(
                state,
                chat_id,
                msg_reply,
                texts::sudo_welcome_html(),
                Some(&sudo_keyboard()),
            )
            .await
            {
                track_panel_message(state, chat_id, panel_id, user_id, msg_reply).await;
            }
            return true;
        }
        OwnerInputState::AddOwner if is_god(state, user_id) => {
            let Some(text) = msg.text() else { return false };
            let target = resolve_user_input(&state.bot, text.trim()).await;
            let Some(u) = target else {
                safe_reply_rich(
                    state,
                    chat_id,
                    msg_reply,
                    format!(
                        "<h4>{} کاربر یافت نشد</h4><p>لطفا آیدی عددی یا یوزرنیم صحیح ارسال کنید.</p>",
                        tag(emoji::CLOSE)
                    ),
                    None,
                )
                .await;
                return true;
            };
            let _ = state
                .db
                .pull_from_id_list("sudoers", "sudo_ids", u.id)
                .await;
            let _ = state.db.pull_from_id_list("vices", "vice_ids", u.id).await;
            let _ = state.db.add_to_id_list("owners", "owner_ids", u.id).await;
            state.owner_input_states.write().await.remove(&user_id);
            let mention = user_display_mention(&u);
            safe_reply_rich(
                state,
                chat_id,
                msg_reply,
                format!(
                    "<h4>{} افزودن مالک</h4><p>کاربر {mention} (<code>{}</code>) به لیست مالکین اضافه شد.</p>",
                    tag(emoji::CROWN),
                    u.id
                ),
                None,
            )
            .await;
            let rows = owner_keyboard(state, user_id).await;
            if let Some(mid) = safe_reply_rich(
                state,
                chat_id,
                msg_reply,
                owner_welcome_html(state, user_id).await,
                Some(&rows),
            )
            .await
            {
                track_panel_message(state, chat_id, mid, user_id, msg_reply).await;
            }
            return true;
        }
        OwnerInputState::AddVice if is_owner(state, user_id).await => {
            let Some(text) = msg.text() else { return false };
            let Some(u) = resolve_user_input(&state.bot, text.trim()).await else {
                safe_reply_rich(
                    state,
                    chat_id,
                    msg_reply,
                    format!(
                        "<h4>{} کاربر یافت نشد</h4><p>لطفا آیدی عددی یا یوزرنیم صحیح ارسال کنید.</p>",
                        tag(emoji::CLOSE)
                    ),
                    None,
                )
                .await;
                return true;
            };
            if is_god(state, u.id) || (is_owner(state, u.id).await && !is_god(state, user_id)) {
                safe_reply_rich(
                    state,
                    chat_id,
                    msg_reply,
                    format!(
                        "<h4>{} عدم دسترسی</h4><p>امکان تغییر مقام مالک اصلی یا مالکین دیگر وجود ندارد.</p>",
                        tag(emoji::BAN)
                    ),
                    None,
                )
                .await;
                return true;
            }
            let _ = state
                .db
                .pull_from_id_list("sudoers", "sudo_ids", u.id)
                .await;
            let _ = state
                .db
                .pull_from_id_list("owners", "owner_ids", u.id)
                .await;
            let _ = state.db.add_to_id_list("vices", "vice_ids", u.id).await;
            state.owner_input_states.write().await.remove(&user_id);
            let mention = user_display_mention(&u);
            safe_reply_rich(
                state,
                chat_id,
                msg_reply,
                format!(
                    "<h4>{} افزودن معاون</h4><p>کاربر {mention} (<code>{}</code>) به لیست معاونین اضافه شد.</p>",
                    tag(emoji::STAR),
                    u.id
                ),
                None,
            )
            .await;
            let rows = owner_keyboard(state, user_id).await;
            if let Some(mid) = safe_reply_rich(
                state,
                chat_id,
                msg_reply,
                owner_welcome_html(state, user_id).await,
                Some(&rows),
            )
            .await
            {
                track_panel_message(state, chat_id, mid, user_id, msg_reply).await;
            }
            return true;
        }
        OwnerInputState::AddSudo if is_vice(state, user_id).await => {
            let Some(text) = msg.text() else { return false };
            let Some(u) = resolve_user_input(&state.bot, text.trim()).await else {
                safe_reply_rich(
                    state,
                    chat_id,
                    msg_reply,
                    format!(
                        "<h4>{} کاربر یافت نشد</h4><p>لطفا آیدی عددی یا یوزرنیم صحیح ارسال کنید.</p>",
                        tag(emoji::CLOSE)
                    ),
                    None,
                )
                .await;
                return true;
            };
            if is_owner(state, u.id).await {
                safe_reply_rich(
                    state,
                    chat_id,
                    msg_reply,
                    format!(
                        "<h4>{} عملیات نامعتبر</h4><p>این شخص مالک ربات است و امکان اجرای این دستور روی او وجود ندارد.</p>",
                        tag(emoji::BAN)
                    ),
                    None,
                )
                .await;
                return true;
            }
            if is_vice(state, u.id).await && !is_owner(state, user_id).await {
                safe_reply_rich(
                    state,
                    chat_id,
                    msg_reply,
                    format!(
                        "<h4>{} عدم دسترسی</h4><p>شما نمی توانید یک معاون دیگر را به سودو تنزل دهید.</p>",
                        tag(emoji::BAN)
                    ),
                    None,
                )
                .await;
                return true;
            }
            let _ = state
                .db
                .pull_from_id_list("owners", "owner_ids", u.id)
                .await;
            let _ = state.db.pull_from_id_list("vices", "vice_ids", u.id).await;
            let _ = state.db.add_to_id_list("sudoers", "sudo_ids", u.id).await;
            state.owner_input_states.write().await.remove(&user_id);
            let mention = user_display_mention(&u);
            safe_reply_rich(
                state,
                chat_id,
                msg_reply,
                format!(
                    "<h4>{} افزودن سودو</h4><p>کاربر {mention} (<code>{}</code>) به لیست سودو اضافه شد.</p>",
                    tag(emoji::WRENCH),
                    u.id
                ),
                None,
            )
            .await;
            let (html, rows) = sudo_manage_data(state).await;
            if let Some(mid) =
                safe_reply_rich(state, chat_id, msg_reply, html, Some(&rows)).await
            {
                track_panel_message(state, chat_id, mid, user_id, msg_reply).await;
            }
            return true;
        }
        OwnerInputState::SetMinMember if is_vice(state, user_id).await => {
            if let Some(num) = msg.text().and_then(|t| t.trim().parse::<i64>().ok()) {
                let _ = state.db.set_min_member_limit(num).await;
                state.owner_input_states.write().await.remove(&user_id);
                if let Some(mid) = safe_reply_rich(
                    state,
                    chat_id,
                    msg_reply,
                    format!(
                        "<h4>{} تنظیم انجام شد</h4><p>حداقل تعداد ممبر برای نصب روی <code>{num}</code> نفر تنظیم شد.</p>",
                        tag(emoji::CHECK)
                    ),
                    None,
                )
                .await
                {
                    tokio::time::sleep(Duration::from_millis(1500)).await;
                    let (html, rows) = settings_panel_data(state).await;
                    safe_edit_rich(state, chat_id, mid, html, Some(&rows), true).await;
                    track_panel_message(state, chat_id, mid, user_id, msg_reply).await;
                }
                return true;
            }
            return false;
        }
        OwnerInputState::SetLimitCount if is_owner(state, user_id).await => {
            if let Some(num) = msg.text().and_then(|t| t.trim().parse::<i64>().ok()) {
                let _ = state.db.set_install_limit_count(num).await;
                state.owner_input_states.write().await.remove(&user_id);
                if let Some(mid) = safe_reply_rich(
                    state,
                    chat_id,
                    msg_reply,
                    format!(
                        "<h4>{} تنظیم انجام شد</h4><p>محدودیت تعداد نصب روی <code>{num}</code> گروه تنظیم شد.</p>",
                        tag(emoji::CHECK)
                    ),
                    None,
                )
                .await
                {
                    tokio::time::sleep(Duration::from_millis(1500)).await;
                    let (html, rows) = limit_panel_data(state).await;
                    safe_edit_rich(state, chat_id, mid, html, Some(&rows), true).await;
                    track_panel_message(state, chat_id, mid, user_id, msg_reply).await;
                }
                return true;
            }
            return false;
        }
        OwnerInputState::AddFsubChannel { reply: panel_reply }
            if is_owner(state, user_id).await =>
        {
            let Some(raw_input) = msg.text().map(str::trim) else {
                return false;
            };
            state.owner_input_states.write().await.remove(&user_id);
            process_fsub_channel_input(
                state,
                chat_id,
                msg_reply,
                panel_reply,
                user_id,
                raw_input,
                None,
            )
            .await;
            return true;
        }
        OwnerInputState::EditFsub {
            index,
            reply: panel_reply,
        } if is_owner(state, user_id).await => {
            let Some(raw_input) = msg.text().map(str::trim) else {
                return false;
            };
            state.owner_input_states.write().await.remove(&user_id);
            process_fsub_channel_input(
                state,
                chat_id,
                msg_reply,
                panel_reply,
                user_id,
                raw_input,
                Some(index),
            )
            .await;
            return true;
        }
        OwnerInputState::BroadcastMsgPv
        | OwnerInputState::BroadcastMsgGroup
        | OwnerInputState::BroadcastFwdPv
        | OwnerInputState::BroadcastFwdGroup
            if is_sudo(state, user_id).await =>
        {
            state.owner_input_states.write().await.remove(&user_id);
            let is_group = matches!(
                st,
                OwnerInputState::BroadcastMsgGroup | OwnerInputState::BroadcastFwdGroup
            );
            let is_fwd = matches!(
                st,
                OwnerInputState::BroadcastFwdPv | OwnerInputState::BroadcastFwdGroup
            );
            execute_broadcast(state, chat_id, msg_reply, msg.id(), user_id, is_group, is_fwd)
                .await;
            return true;
        }
        OwnerInputState::SetCacheChannel { reply: panel_reply }
            if is_sudo(state, user_id).await =>
        {
            let forwarded_cid = extract_forwarded_channel_id(msg);
            let parsed = if let Some(cid) = forwarded_cid {
                Ok(CacheChannelTarget::ChatId(cid))
            } else if let Some(raw_text) = msg.text().map(str::trim) {
                parse_cache_channel_spec(raw_text)
            } else {
                Err("لطفا آیدی عددی کانال، یوزرنیم (@channel)، لینک پست یا یک پیام فروارد شده از کانال بفرستید.")
            };
            match parsed {
                Ok(target) => {
                    state.owner_input_states.write().await.remove(&user_id);
                    verify_and_save_cache_channel(
                        state,
                        chat_id,
                        msg_reply,
                        panel_reply,
                        user_id,
                        target,
                    )
                    .await;
                }
                Err(reason) => {
                    let cancel_rows = vec![vec![Btn::cb_icon(
                        emoji::BACK,
                        "انصراف و بازگشت",
                        "cancel_input_cache",
                    )]];
                    safe_reply_rich(
                        state,
                        chat_id,
                        msg_reply,
                        format!(
                            "<h4>{} ورودی نامعتبر است</h4><p>{}</p>",
                            tag(emoji::WARN),
                            escape_html(reason)
                        ),
                        Some(&cancel_rows),
                    )
                    .await;
                }
            }
            return true;
        }
        _ => {}
    }

    false
}

pub async fn handle_message(state: &Arc<AppState>, msg: &IncomingMessage) -> bool {
    let Some(text) = msg.text().map(str::trim) else {
        return false;
    };
    let Some(user_id) = msg.sender_user_id() else {
        return false;
    };
    let Some(chat_id) = msg.peer_id().map(peer_to_bot_id) else {
        return false;
    };
    let reply = ReplyTarget::from_msg(msg);

    if text == "پنل مالک" {
        if !is_vice(state, user_id).await {
            return true;
        }
        let rows = owner_keyboard(state, user_id).await;
        if let Some(mid) = safe_reply_rich(
            state,
            chat_id,
            reply,
            owner_welcome_html(state, user_id).await,
            Some(&rows),
        )
        .await
        {
            track_panel_message(state, chat_id, mid, user_id, reply).await;
        }
        return true;
    }

    if text == "پنل سودو" {
        if !is_sudo(state, user_id).await {
            return true;
        }
        if let Some(mid) = safe_reply_rich(
            state,
            chat_id,
            reply,
            texts::sudo_welcome_html(),
            Some(&sudo_keyboard()),
        )
        .await
        {
            track_panel_message(state, chat_id, mid, user_id, reply).await;
        }
        return true;
    }

    if text == "پنل کش" || SET_CACHE_TXT_RE.is_match(text) {
        if !is_sudo(state, user_id).await {
            return true;
        }
        if let Some(caps) = SET_CACHE_TXT_RE.captures(text)
            && let Some(arg) = caps.get(1).map(|m| m.as_str().trim())
            && !arg.is_empty()
        {
            match parse_cache_channel_spec(arg) {
                Ok(target) => {
                    verify_and_save_cache_channel(state, chat_id, reply, reply, user_id, target)
                        .await;
                }
                Err(reason) => {
                    safe_reply_rich(
                        state,
                        chat_id,
                        reply,
                        format!(
                            "<h4>{} فرمت کانال نامعتبر است</h4><p>{}</p>",
                            tag(emoji::WARN),
                            escape_html(reason)
                        ),
                        None,
                    )
                    .await;
                }
            }
            return true;
        }
        let (html, rows) = cache_panel_data(state, user_id).await;
        if let Some(mid) = safe_reply_rich(state, chat_id, reply, html, Some(&rows)).await {
            track_panel_message(state, chat_id, mid, user_id, reply).await;
        }
        return true;
    }

    if is_god(state, user_id)
        && let Some(caps) = ADD_OWNER_RE.captures(text)
    {
        let Some(target) =
            resolve_cmd_target(state, msg, chat_id, caps.get(1).map(|m| m.as_str())).await
        else {
            safe_reply_rich(
                state,
                chat_id,
                reply,
                format!(
                    "<h4>{} کاربر یافت نشد</h4><p>لطفا روی پیام کاربر ریپلای بزنید یا آیدی/یوزرنیم او را بنویسید.</p>",
                    tag(emoji::CLOSE)
                ),
                None,
            )
            .await;
            return true;
        };
        if is_god(state, target.id) || (is_owner(state, target.id).await && !is_god(state, user_id))
        {
            safe_reply_rich(
                state,
                chat_id,
                reply,
                format!(
                    "<h4>{} عدم دسترسی</h4><p>امکان تغییر مقام مالک ربات وجود ندارد.</p>",
                    tag(emoji::BAN)
                ),
                None,
            )
            .await;
            return true;
        }
        let _ = state
            .db
            .pull_from_id_list("sudoers", "sudo_ids", target.id)
            .await;
        let _ = state
            .db
            .pull_from_id_list("vices", "vice_ids", target.id)
            .await;
        let _ = state
            .db
            .add_to_id_list("owners", "owner_ids", target.id)
            .await;
        let mention = user_display_mention(&target);
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!(
                "<h4>{} افزودن مالک</h4><p>کاربر {mention} به لیست مالکین اضافه شد.</p>",
                tag(emoji::CROWN)
            ),
            None,
        )
        .await;
        return true;
    }

    if is_god(state, user_id)
        && let Some(caps) = REM_OWNER_RE.captures(text)
    {
        let Some(target) =
            resolve_cmd_target(state, msg, chat_id, caps.get(2).map(|m| m.as_str())).await
        else {
            safe_reply_rich(
                state,
                chat_id,
                reply,
                format!(
                    "<h4>{} کاربر یافت نشد</h4><p>لطفا روی پیام کاربر ریپلای بزنید یا آیدی/یوزرنیم او را بنویسید.</p>",
                    tag(emoji::CLOSE)
                ),
                None,
            )
            .await;
            return true;
        };
        if target.id == user_id || is_god(state, target.id) {
            safe_reply_rich(
                state,
                chat_id,
                reply,
                format!(
                    "<h4>{} عملیات نامعتبر</h4><p>شما نمی توانید خودتان را عزل کنید.</p>",
                    tag(emoji::BAN)
                ),
                None,
            )
            .await;
            return true;
        }
        let _ = state
            .db
            .pull_from_id_list("owners", "owner_ids", target.id)
            .await;
        let mention = user_display_mention(&target);
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!(
                "<h4>{} عزل مالک</h4><p>کاربر {mention} از مقام مالکیت عزل شد.</p>",
                tag(emoji::DOWN)
            ),
            None,
        )
        .await;
        return true;
    }

    if text == "لیست مالک" {
        if !is_vice(state, user_id).await {
            return true;
        }
        let owners = state
            .db
            .get_id_list("owners", "owner_ids")
            .await
            .unwrap_or_default();
        if owners.is_empty() {
            safe_reply_rich(
                state,
                chat_id,
                reply,
                format!(
                    "<h4>{} لیست مالکین</h4><p>لیست مالکین خالی است.</p>",
                    tag(emoji::CROWN)
                ),
                None,
            )
            .await;
            return true;
        }
        let html = format_uid_list_html(&state.bot, emoji::CROWN, "لیست مالکین ربات", &owners).await;
        safe_reply_rich(state, chat_id, reply, html, None).await;
        return true;
    }

    if let Some(caps) = ADD_VICE_RE.captures(text) {
        if !is_owner(state, user_id).await {
            return true;
        }
        let Some(target) =
            resolve_cmd_target(state, msg, chat_id, caps.get(1).map(|m| m.as_str())).await
        else {
            safe_reply_rich(
                state,
                chat_id,
                reply,
                format!(
                    "<h4>{} کاربر یافت نشد</h4><p>لطفا روی پیام کاربر ریپلای بزنید یا آیدی/یوزرنیم او را بنویسید.</p>",
                    tag(emoji::CLOSE)
                ),
                None,
            )
            .await;
            return true;
        };
        if is_god(state, target.id) || (is_owner(state, target.id).await && !is_god(state, user_id))
        {
            safe_reply_rich(
                state,
                chat_id,
                reply,
                format!(
                    "<h4>{} عدم دسترسی</h4><p>امکان تغییر مقام مالک ربات وجود ندارد.</p>",
                    tag(emoji::BAN)
                ),
                None,
            )
            .await;
            return true;
        }
        let _ = state
            .db
            .pull_from_id_list("sudoers", "sudo_ids", target.id)
            .await;
        let _ = state
            .db
            .pull_from_id_list("owners", "owner_ids", target.id)
            .await;
        let _ = state
            .db
            .add_to_id_list("vices", "vice_ids", target.id)
            .await;
        let mention = user_display_mention(&target);
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!(
                "<h4>{} افزودن معاون</h4><p>کاربر {mention} به لیست معاونین اضافه شد.</p>",
                tag(emoji::STAR)
            ),
            None,
        )
        .await;
        return true;
    }

    if let Some(caps) = REM_VICE_RE.captures(text) {
        if !is_owner(state, user_id).await {
            return true;
        }
        let Some(target) =
            resolve_cmd_target(state, msg, chat_id, caps.get(2).map(|m| m.as_str())).await
        else {
            safe_reply_rich(
                state,
                chat_id,
                reply,
                format!(
                    "<h4>{} کاربر یافت نشد</h4><p>لطفا روی پیام کاربر ریپلای بزنید یا آیدی/یوزرنیم او را بنویسید.</p>",
                    tag(emoji::CLOSE)
                ),
                None,
            )
            .await;
            return true;
        };
        let _ = state
            .db
            .pull_from_id_list("vices", "vice_ids", target.id)
            .await;
        let mention = user_display_mention(&target);
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!(
                "<h4>{} عزل معاون</h4><p>کاربر {mention} از مقام معاونت عزل شد.</p>",
                tag(emoji::DOWN)
            ),
            None,
        )
        .await;
        return true;
    }

    if text == "لیست معاون" {
        if !is_owner(state, user_id).await {
            return true;
        }
        let vices = state
            .db
            .get_id_list("vices", "vice_ids")
            .await
            .unwrap_or_default();
        if vices.is_empty() {
            safe_reply_rich(
                state,
                chat_id,
                reply,
                format!(
                    "<h4>{} لیست معاونین</h4><p>لیست معاونین خالی است.</p>",
                    tag(emoji::STAR)
                ),
                None,
            )
            .await;
            return true;
        }
        let html = format_uid_list_html(&state.bot, emoji::STAR, "لیست معاونین ربات", &vices).await;
        safe_reply_rich(state, chat_id, reply, html, None).await;
        return true;
    }

    if let Some(caps) = ADD_SUDO_RE.captures(text) {
        if !is_vice(state, user_id).await {
            return true;
        }
        let Some(target) =
            resolve_cmd_target(state, msg, chat_id, caps.get(1).map(|m| m.as_str())).await
        else {
            safe_reply_rich(
                state,
                chat_id,
                reply,
                format!(
                    "<h4>{} کاربر یافت نشد</h4><p>لطفا روی پیام کاربر ریپلای بزنید یا آیدی/یوزرنیم او را بنویسید.</p>",
                    tag(emoji::CLOSE)
                ),
                None,
            )
            .await;
            return true;
        };
        if is_owner(state, target.id).await {
            safe_reply_rich(
                state,
                chat_id,
                reply,
                format!(
                    "<h4>{} عملیات نامعتبر</h4><p>این شخص مالک ربات است و امکان اجرای این دستور وجود ندارد.</p>",
                    tag(emoji::BAN)
                ),
                None,
            )
            .await;
            return true;
        }
        if is_vice(state, target.id).await && !is_owner(state, user_id).await {
            safe_reply_rich(
                state,
                chat_id,
                reply,
                format!(
                    "<h4>{} عدم دسترسی</h4><p>شما نمی توانید یک معاون دیگر را به سودو تنزل دهید.</p>",
                    tag(emoji::BAN)
                ),
                None,
            )
            .await;
            return true;
        }
        let _ = state
            .db
            .pull_from_id_list("owners", "owner_ids", target.id)
            .await;
        let _ = state
            .db
            .pull_from_id_list("vices", "vice_ids", target.id)
            .await;
        let _ = state
            .db
            .add_to_id_list("sudoers", "sudo_ids", target.id)
            .await;
        let mention = user_display_mention(&target);
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!(
                "<h4>{} افزودن سودو</h4><p>کاربر {mention} به لیست سودو اضافه شد.</p>",
                tag(emoji::WRENCH)
            ),
            None,
        )
        .await;
        return true;
    }

    if let Some(caps) = REM_SUDO_RE.captures(text) {
        if !is_vice(state, user_id).await {
            return true;
        }
        let target_id =
            resolve_cmd_target_id(state, msg, chat_id, caps.get(1).map(|m| m.as_str())).await;
        let Some(tid) = target_id else {
            safe_reply_rich(
                state,
                chat_id,
                reply,
                format!(
                    "<h4>{} کاربر یافت نشد</h4><p>لطفا روی پیام کاربر ریپلای بزنید یا آیدی/یوزرنیم او را بنویسید.</p>",
                    tag(emoji::CLOSE)
                ),
                None,
            )
            .await;
            return true;
        };
        let _ = state.db.pull_from_id_list("sudoers", "sudo_ids", tid).await;
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!(
                "<h4>{} حذف سودو</h4><p>کاربر <code>{tid}</code> از لیست سودو حذف شد.</p>",
                tag(emoji::TRASH)
            ),
            None,
        )
        .await;
        return true;
    }

    if let Some(caps) = AZL_SUDO_RE.captures(text) {
        if !is_vice(state, user_id).await {
            return true;
        }
        let Some(target) =
            resolve_cmd_target(state, msg, chat_id, caps.get(1).map(|m| m.as_str())).await
        else {
            safe_reply_rich(
                state,
                chat_id,
                reply,
                format!(
                    "<h4>{} کاربر یافت نشد</h4><p>لطفا روی پیام کاربر ریپلای بزنید یا آیدی/یوزرنیم او را بنویسید.</p>",
                    tag(emoji::CLOSE)
                ),
                None,
            )
            .await;
            return true;
        };
        if is_owner(state, target.id).await {
            safe_reply_rich(
                state,
                chat_id,
                reply,
                format!(
                    "<h4>{} عملیات نامعتبر</h4><p>این شخص مالک ربات است و امکان اجرای این دستور وجود ندارد.</p>",
                    tag(emoji::BAN)
                ),
                None,
            )
            .await;
            return true;
        }
        if is_vice(state, target.id).await && !is_owner(state, user_id).await {
            safe_reply_rich(
                state,
                chat_id,
                reply,
                format!(
                    "<h4>{} عدم دسترسی</h4><p>شما نمی توانید یک معاون دیگر را عزل کنید.</p>",
                    tag(emoji::BAN)
                ),
                None,
            )
            .await;
            return true;
        }
        let _ = state
            .db
            .pull_from_id_list("sudoers", "sudo_ids", target.id)
            .await;
        let mention = user_display_mention(&target);
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!(
                "<h4>{} عزل سودو</h4><p>کاربر {mention} با موفقیت عزل شد.</p>",
                tag(emoji::DOWN)
            ),
            None,
        )
        .await;
        return true;
    }

    if text == "لیست سودو" {
        if !is_sudo(state, user_id).await {
            return true;
        }
        let sudoers = state
            .db
            .get_id_list("sudoers", "sudo_ids")
            .await
            .unwrap_or_default();
        if sudoers.is_empty() {
            safe_reply_rich(
                state,
                chat_id,
                reply,
                format!(
                    "<h4>{} لیست سودو</h4><p>لیست سودو خالی است.</p>",
                    tag(emoji::WRENCH)
                ),
                None,
            )
            .await;
            return true;
        }
        let html = format_uid_list_html(&state.bot, emoji::WRENCH, "لیست سودوهای ربات", &sudoers).await;
        safe_reply_rich(state, chat_id, reply, html, None).await;
        return true;
    }

    if let Some(caps) = TOGGLE_MOD_TXT_RE.captures(text) {
        if !is_vice(state, user_id).await {
            return true;
        }
        let name = &caps[1];
        let state_str = &caps[2];
        let key = match name {
            "یوتیوب" => "yt",
            "ملودی" => "mz",
            "سینما" => "cinema",
            _ => "md",
        };
        let active = state_str == "روشن";
        let _ = state.db.set_module_flag(key, active).await;
        let sym = if active { tag(emoji::CHECK) } else { tag(emoji::CLOSE) };
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!(
                "<h4>{} تنظیم ماژول</h4><p>وضعیت <b>{name}</b> به <b>{state_str}</b> تغییر یافت {sym}</p>",
                tag(emoji::GEAR)
            ),
            None,
        )
        .await;
        return true;
    }

    if let Some(caps) = TOGGLE_FSUB_TXT_RE.captures(text) {
        if !is_owner(state, user_id).await {
            return true;
        }
        let state_str = &caps[1];
        let active = state_str == "روشن";
        let _ = state.db.set_fsub_active(active).await;
        let sym = if active { tag(emoji::CHECK) } else { tag(emoji::CLOSE) };
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!(
                "<h4>{} جوین اجباری</h4><p>وضعیت جوین اجباری به <b>{state_str}</b> تغییر یافت {sym}</p>",
                tag(emoji::LOCK)
            ),
            None,
        )
        .await;
        return true;
    }

    if text == "لیست گروه ها" {
        if !is_sudo(state, user_id).await {
            return true;
        }
        send_active_groups_file(state, chat_id, reply).await;
        return true;
    }

    if text == "لیست گروه اخراجی" {
        if !is_sudo(state, user_id).await {
            return true;
        }
        send_kicked_groups_file(state, chat_id, reply).await;
        return true;
    }

    if let Some(caps) = SET_LIMIT_TXT_RE.captures(text) {
        if !is_owner(state, user_id).await {
            return true;
        }
        if let Ok(num) = caps[1].parse::<i64>() {
            let _ = state.db.set_install_limit_count(num).await;
            safe_reply_rich(
                state,
                chat_id,
                reply,
                format!(
                    "<h4>{} سقف نصب</h4><p>محدودیت نصب روی <code>{num}</code> گروه تنظیم شد {}</p>",
                    tag(emoji::NUM),
                    tag(emoji::CHECK)
                ),
                None,
            )
            .await;
        } else {
            safe_reply_rich(
                state,
                chat_id,
                reply,
                format!(
                    "<h4>{} خطای ورودی</h4><p>خطا در خواندن عدد محدودیت.</p>",
                    tag(emoji::CLOSE)
                ),
                None,
            )
            .await;
        }
        return true;
    }

    if let Some(caps) = TOGGLE_LIMIT_TXT_RE.captures(text) {
        if !is_owner(state, user_id).await {
            return true;
        }
        let state_str = &caps[1];
        let active = state_str == "روشن";
        let _ = state.db.set_install_limit_active(active).await;
        let sym = if active { tag(emoji::CHECK) } else { tag(emoji::CLOSE) };
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!(
                "<h4>{} محدودیت نصب</h4><p>محدودیت نصب <b>{state_str}</b> شد {sym}</p>",
                tag(emoji::NUM)
            ),
            None,
        )
        .await;
        return true;
    }

    if let Some(caps) = TOGGLE_LEAVE_TXT_RE.captures(text) {
        if !is_owner(state, user_id).await {
            return true;
        }
        let state_str = &caps[1];
        let active = state_str == "روشن";
        let _ = state.db.set_install_auto_leave(active).await;
        let sym = if active { tag(emoji::CHECK) } else { tag(emoji::CLOSE) };
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!(
                "<h4>{} خروج خودکار</h4><p>خروج خودکار <b>{state_str}</b> شد {sym}</p>",
                tag(emoji::DOOR)
            ),
            None,
        )
        .await;
        return true;
    }

    false
}

pub async fn handle_callback(state: &Arc<AppState>, query: &CallbackQuery) -> bool {
    let Some(data) = query.data() else {
        return false;
    };
    if data == "owner_helpers" {
        return false;
    }
    if !OWNER_PANEL_REGEX.is_match(data) {
        return false;
    }
    let Some(chat_id) = query.chat_peer.as_ref().map(peer_to_bot_id) else {
        return false;
    };
    let msg_id = query.message_id.unwrap_or(0);
    let user_id = query.user_id;

    if msg_id != 0
        && let Some(meta) = state.panel_requesters.read().await.get(&(chat_id, msg_id))
        && meta.owner_id != user_id
    {
        answer_callback(
            state,
            query,
            Some("• این پنل مخصوص درخواست کننده است!"),
            true,
        )
        .await;
        return true;
    }

    match required_panel_role(data) {
        Some(PanelRoleRequired::God) if !is_god(state, user_id) => {
            answer_callback(
                state,
                query,
                Some("⛔️ این بخش فقط مخصوص سازنده اصلی ربات است!"),
                true,
            )
            .await;
            return true;
        }
        Some(PanelRoleRequired::Owner) if !is_owner(state, user_id).await => {
            answer_callback(
                state,
                query,
                Some("⛔️ این بخش فقط مخصوص مالکین ربات است!"),
                true,
            )
            .await;
            return true;
        }
        Some(PanelRoleRequired::Vice) if !is_vice(state, user_id).await => {
            answer_callback(
                state,
                query,
                Some("⛔️ این بخش فقط مخصوص مالک و معاونین ربات است!"),
                true,
            )
            .await;
            return true;
        }
        Some(PanelRoleRequired::Sudo) if !is_sudo(state, user_id).await => {
            answer_callback(
                state,
                query,
                Some("⛔️ شما به پنل مدیریت ربات دسترسی ندارید!"),
                true,
            )
            .await;
            return true;
        }
        None => {
            answer_callback(state, query, Some("⛔️ دستور پنل معتبر نیست!"), true).await;
            return true;
        }
        _ => {}
    }

    let stored_reply = get_panel_reply(state, chat_id, msg_id).await;

    match data {
        "close_panel" => {
            answer_callback(state, query, None, false).await;
            if msg_id != 0 {
                let closer_html = match fetch_single_user(&state.bot, user_id.into()).await {
                    Some(u) => user_display_mention(&u),
                    None => html_mention(user_id, "مدیر"),
                };
                let rows = vec![vec![Btn::cb_icon(
                    emoji::UP,
                    "باز کردن پنل مدیریت",
                    "reopen_owner_panel",
                )]];
                safe_edit_rich(
                    state,
                    chat_id,
                    msg_id,
                    texts::owner_panel_closed_html(&closer_html),
                    Some(&rows),
                    true,
                )
                .await;
            }
        }
        "reopen_owner_panel" => {
            answer_callback(state, query, None, false).await;
            if is_vice(state, user_id).await {
                let rows = owner_keyboard(state, user_id).await;
                safe_edit_rich(
                    state,
                    chat_id,
                    msg_id,
                    owner_welcome_html(state, user_id).await,
                    Some(&rows),
                    true,
                )
                .await;
            } else {
                safe_edit_rich(
                    state,
                    chat_id,
                    msg_id,
                    texts::sudo_welcome_html(),
                    Some(&sudo_keyboard()),
                    true,
                )
                .await;
            }
        }
        "back_to_owner_panel" => {
            answer_callback(state, query, None, false).await;
            let rows = owner_keyboard(state, user_id).await;
            safe_edit_rich(
                state,
                chat_id,
                msg_id,
                owner_welcome_html(state, user_id).await,
                Some(&rows),
                true,
            )
            .await;
        }
        "sudo_panel_home" => {
            answer_callback(state, query, None, false).await;
            safe_edit_rich(
                state,
                chat_id,
                msg_id,
                texts::sudo_welcome_html(),
                Some(&sudo_keyboard()),
                true,
            )
            .await;
        }
        "owner_help" => {
            answer_callback(state, query, None, false).await;
            let (help_text, back_data) = if is_god(state, user_id) {
                (texts::god_help_html(), "back_to_owner_panel")
            } else if is_owner(state, user_id).await {
                (texts::owner_help_html(), "back_to_owner_panel")
            } else if is_vice(state, user_id).await {
                (texts::vice_help_html(), "back_to_owner_panel")
            } else {
                (texts::sudo_help_html(), "sudo_panel_home")
            };
            let rows = vec![vec![Btn::cb_icon(emoji::BACK, "بازگشت", back_data)]];
            safe_edit_rich(state, chat_id, msg_id, help_text, Some(&rows), true).await;
        }
        "owner_stats" => {
            answer_callback(state, query, None, false).await;
            let active_groups = state.db.count_groups().await.unwrap_or(0);
            let kicked_groups = state
                .db
                .kicked_groups
                .count_documents(bson::doc! {})
                .await
                .unwrap_or(0);
            let install_s = state.db.get_install_settings().await.unwrap_or_default();
            let fsub_s = state.db.get_fsub_settings().await.unwrap_or_default();
            let min_limit = state.db.get_min_member_limit().await.unwrap_or(0);
            let sudo_count = state
                .db
                .get_id_list("sudoers", "sudo_ids")
                .await
                .map(|v| v.len())
                .unwrap_or(0);
            let users_count = state.db.count_users().await.unwrap_or(0);
            let html = texts::owner_stats_html(
                active_groups,
                kicked_groups,
                users_count,
                install_s.limit_count,
                min_limit,
                fsub_s.channels.len(),
                sudo_count,
            );
            let back_data = if is_vice(state, user_id).await {
                "back_to_owner_panel"
            } else {
                "sudo_panel_home"
            };
            let rows = vec![
                vec![
                    Btn::cb_icon(emoji::FOLDER, "لیست گروه ها", "get_active_list_file"),
                    Btn::cb_icon(emoji::DOOR, "لیست اخراجی ها", "get_kicked_list_file"),
                ],
                vec![Btn::cb_icon(emoji::BACK, "بازگشت", back_data)],
            ];
            safe_edit_rich(state, chat_id, msg_id, html, Some(&rows), true).await;
        }
        "get_active_list_file" => {
            answer_callback(state, query, Some("در حال آماده سازی لیست گروه ها…"), false).await;
            let reply_to = if stored_reply.message_id.is_some() {
                stored_reply
            } else {
                ReplyTarget::on(msg_id)
            };
            send_active_groups_file(state, chat_id, reply_to).await;
        }
        "get_kicked_list_file" => {
            answer_callback(state, query, Some("در حال آماده سازی لیست اخراجی ها…"), false).await;
            let reply_to = if stored_reply.message_id.is_some() {
                stored_reply
            } else {
                ReplyTarget::on(msg_id)
            };
            send_kicked_groups_file(state, chat_id, reply_to).await;
        }
        "owner_addowner" => {
            answer_callback(state, query, None, false).await;
            state
                .owner_input_states
                .write()
                .await
                .insert(user_id, OwnerInputState::AddOwner);
            let rows = vec![vec![Btn::cb_icon(
                emoji::CLOSE,
                "انصراف و بازگشت",
                "cancel_input_owner",
            )]];
            replace_panel_msg(
                state,
                chat_id,
                msg_id,
                user_id,
                &format!(
                    "<h4>{} افزودن مالک جدید</h4><p>لطفا <b>آیدی عددی</b> یا <b>یوزرنیم</b> کاربر مورد نظر را ارسال کنید:</p>",
                    tag(emoji::CROWN)
                ),
                &rows,
            )
            .await;
        }
        "cancel_input_owner" => {
            answer_callback(state, query, None, false).await;
            state.owner_input_states.write().await.remove(&user_id);
            let rows = owner_keyboard(state, user_id).await;
            replace_panel_msg(
                state,
                chat_id,
                msg_id,
                user_id,
                &owner_welcome_html(state, user_id).await,
                &rows,
            )
            .await;
        }
        "owner_ownerlist" => {
            answer_callback(state, query, None, false).await;
            render_owner_list(state, chat_id, msg_id).await;
        }
        _ if data.starts_with("remove_owner_list_") => {
            let tid: i64 = data
                .trim_start_matches("remove_owner_list_")
                .parse()
                .unwrap_or(0);
            if tid == user_id || is_god(state, tid) {
                answer_callback(
                    state,
                    query,
                    Some("• شما نمی توانید خودتان را عزل کنید!"),
                    true,
                )
                .await;
                return true;
            }
            let _ = state.db.pull_from_id_list("owners", "owner_ids", tid).await;
            answer_callback(state, query, Some("مالک با موفقیت حذف شد ✓"), true).await;
            render_owner_list(state, chat_id, msg_id).await;
        }
        "owner_addvice" => {
            answer_callback(state, query, None, false).await;
            state
                .owner_input_states
                .write()
                .await
                .insert(user_id, OwnerInputState::AddVice);
            let rows = vec![vec![Btn::cb_icon(
                emoji::CLOSE,
                "انصراف و بازگشت",
                "cancel_input_vice",
            )]];
            replace_panel_msg(
                state,
                chat_id,
                msg_id,
                user_id,
                &format!(
                    "<h4>{} افزودن معاون جدید</h4><p>لطفا <b>آیدی عددی</b> یا <b>یوزرنیم</b> کاربر مورد نظر را ارسال کنید:</p>",
                    tag(emoji::STAR)
                ),
                &rows,
            )
            .await;
        }
        "cancel_input_vice" => {
            answer_callback(state, query, None, false).await;
            state.owner_input_states.write().await.remove(&user_id);
            let rows = owner_keyboard(state, user_id).await;
            replace_panel_msg(
                state,
                chat_id,
                msg_id,
                user_id,
                &owner_welcome_html(state, user_id).await,
                &rows,
            )
            .await;
        }
        "owner_vicelist" => {
            answer_callback(state, query, None, false).await;
            render_vice_list(state, chat_id, msg_id).await;
        }
        _ if data.starts_with("remove_vice_list_") => {
            let tid: i64 = data
                .trim_start_matches("remove_vice_list_")
                .parse()
                .unwrap_or(0);
            let _ = state.db.pull_from_id_list("vices", "vice_ids", tid).await;
            answer_callback(state, query, Some("معاون با موفقیت حذف شد ✓"), true).await;
            render_vice_list(state, chat_id, msg_id).await;
        }
        "owner_sudolist" | "del_sudo_btn" => {
            answer_callback(state, query, None, false).await;
            render_sudo_list(state, chat_id, msg_id, user_id).await;
        }
        _ if data.starts_with("view_sudo_") => {
            answer_callback(state, query, None, false).await;
            let tid: i64 = data.trim_start_matches("view_sudo_").parse().unwrap_or(0);
            let user_icon = tag(emoji::USER);
            let info = match fetch_single_user(&state.bot, tid.into()).await {
                Some(u) => {
                    let mention = user_display_mention(&u);
                    let uname = u
                        .username
                        .as_deref()
                        .filter(|s| !s.is_empty())
                        .map(|s| format!("@{s}"))
                        .unwrap_or_else(|| String::from("ندارد"));
                    format!(
                        r#"<h3>{user_icon} مشخصات سودو</h3>
<table bordered striped compact>
<tr><th>فیلد</th><th>مقدار</th></tr>
<tr><td><b>نام</b></td><td>{mention}</td></tr>
<tr><td><b>یوزرنیم</b></td><td>{}</td></tr>
<tr><td><b>آیدی عددی</b></td><td><code>{}</code></td></tr>
</table>"#,
                        escape_html(&uname),
                        u.id
                    )
                }
                None => format!(
                    "<h3>{user_icon} مشخصات سودو</h3><p>کاربر یافت نشد</p><p>آیدی عددی: <code>{tid}</code></p>"
                ),
            };
            let mut rows = vec![vec![Btn::copy_icon(
                emoji::CLIP,
                "کپی آیدی عددی",
                tid.to_string(),
            )]];
            if is_vice(state, user_id).await {
                rows.push(vec![Btn::cb_icon(
                    emoji::TRASH,
                    "حذف سودو",
                    format!("remove_sudo_list_{tid}"),
                )]);
                if is_owner(state, user_id).await {
                    rows.push(vec![Btn::cb_icon(
                        emoji::UP,
                        "ارتقا به معاون",
                        format!("promote_to_vice_{tid}"),
                    )]);
                }
                if is_god(state, user_id) {
                    rows.push(vec![Btn::cb_icon(
                        emoji::UP,
                        "ارتقا به مالک",
                        format!("promote_to_owner_{tid}"),
                    )]);
                }
            }
            rows.push(vec![Btn::cb_icon(emoji::BACK, "بازگشت", "owner_sudolist")]);
            safe_edit_rich(state, chat_id, msg_id, info, Some(&rows), true).await;
        }
        _ if data.starts_with("promote_to_owner_") => {
            if !is_god(state, user_id) {
                answer_callback(state, query, Some("⛔️ فقط سازنده اصلی دسترسی دارد."), true).await;
                return true;
            }
            let tid: i64 = data
                .trim_start_matches("promote_to_owner_")
                .parse()
                .unwrap_or(0);
            if is_god(state, tid) {
                answer_callback(state, query, Some("⛔️ سازنده اصلی نیازی به ارتقا ندارد."), true).await;
                return true;
            }
            let _ = state.db.pull_from_id_list("sudoers", "sudo_ids", tid).await;
            let _ = state.db.pull_from_id_list("vices", "vice_ids", tid).await;
            let _ = state.db.add_to_id_list("owners", "owner_ids", tid).await;
            answer_callback(
                state,
                query,
                Some("کاربر با موفقیت به مقام مالک ارتقا یافت ✅"),
                true,
            )
            .await;
            render_sudo_list(state, chat_id, msg_id, user_id).await;
        }
        _ if data.starts_with("promote_to_vice_") => {
            if !is_owner(state, user_id).await {
                answer_callback(state, query, Some("⛔️ فقط مالکین دسترسی دارند."), true).await;
                return true;
            }
            let tid: i64 = data
                .trim_start_matches("promote_to_vice_")
                .parse()
                .unwrap_or(0);
            if is_god(state, tid) || (is_owner(state, tid).await && !is_god(state, user_id)) {
                answer_callback(state, query, Some("⛔️ امکان تنزل مالک ربات وجود ندارد."), true).await;
                return true;
            }
            let _ = state.db.pull_from_id_list("sudoers", "sudo_ids", tid).await;
            let _ = state.db.pull_from_id_list("owners", "owner_ids", tid).await;
            let _ = state.db.add_to_id_list("vices", "vice_ids", tid).await;
            answer_callback(
                state,
                query,
                Some("کاربر با موفقیت به مقام معاون ارتقا یافت ✅"),
                true,
            )
            .await;
            render_sudo_list(state, chat_id, msg_id, user_id).await;
        }
        _ if data.starts_with("remove_sudo_list_") => {
            if !is_vice(state, user_id).await {
                answer_callback(state, query, Some("⛔️ عدم دسترسی!"), true).await;
                return true;
            }
            let tid: i64 = data
                .trim_start_matches("remove_sudo_list_")
                .parse()
                .unwrap_or(0);
            if is_owner(state, tid).await || (is_vice(state, tid).await && !is_owner(state, user_id).await) {
                answer_callback(state, query, Some("⛔️ امکان حذف این مقام وجود ندارد."), true).await;
                return true;
            }
            let _ = state.db.pull_from_id_list("sudoers", "sudo_ids", tid).await;
            answer_callback(state, query, Some("سودو با موفقیت حذف شد ✓"), true).await;
            render_sudo_list(state, chat_id, msg_id, user_id).await;
        }
        "owner_sudo" => {
            answer_callback(state, query, None, false).await;
            let (html, rows) = sudo_manage_data(state).await;
            safe_edit_rich(state, chat_id, msg_id, html, Some(&rows), true).await;
        }
        "toggle_sudo_system" => {
            answer_callback(state, query, None, false).await;
            let cur = state.db.is_sudo_system_active().await.unwrap_or(true);
            let _ = state.db.set_sudo_system_active(!cur).await;
            let (html, rows) = sudo_manage_data(state).await;
            safe_edit_rich(state, chat_id, msg_id, html, Some(&rows), true).await;
        }
        "add_sudo_btn" => {
            answer_callback(state, query, None, false).await;
            state
                .owner_input_states
                .write()
                .await
                .insert(user_id, OwnerInputState::AddSudo);
            let rows = vec![vec![Btn::cb_icon(
                emoji::CLOSE,
                "انصراف و بازگشت",
                "cancel_input_sudo",
            )]];
            replace_panel_msg(
                state,
                chat_id,
                msg_id,
                user_id,
                &format!(
                    "<h4>{} افزودن سودو</h4><p>لطفا <b>آیدی عددی</b> یا <b>یوزرنیم</b> کاربر را ارسال کنید:</p>",
                    tag(emoji::WRENCH)
                ),
                &rows,
            )
            .await;
        }
        "cancel_input_sudo" => {
            answer_callback(state, query, None, false).await;
            state.owner_input_states.write().await.remove(&user_id);
            let (html, rows) = sudo_manage_data(state).await;
            replace_panel_msg(state, chat_id, msg_id, user_id, &html, &rows).await;
        }
        "report_to_owner" => {
            answer_callback(state, query, None, false).await;
            state
                .owner_input_states
                .write()
                .await
                .insert(user_id, OwnerInputState::ReportToOwner);
            let rows = vec![vec![Btn::cb_icon(
                emoji::CLOSE,
                "انصراف و بازگشت",
                "cancel_input_report",
            )]];
            replace_panel_msg(
                state,
                chat_id,
                msg_id,
                user_id,
                &format!(
                    "<h4>{} ارسال گزارش به مالک</h4><p>لطفا متن گزارش یا پیام خود را ارسال کنید:</p>",
                    tag(emoji::INBOX)
                ),
                &rows,
            )
            .await;
        }
        "cancel_input_report" => {
            answer_callback(state, query, None, false).await;
            state.owner_input_states.write().await.remove(&user_id);
            safe_edit_rich(
                state,
                chat_id,
                msg_id,
                texts::sudo_welcome_html(),
                Some(&sudo_keyboard()),
                true,
            )
            .await;
        }
        "owner_broadcast" | "cancel_input_broadcast" => {
            answer_callback(state, query, None, false).await;
            state.owner_input_states.write().await.remove(&user_id);
            let back_data = if is_vice(state, user_id).await {
                "back_to_owner_panel"
            } else {
                "sudo_panel_home"
            };
            let rows = vec![
                vec![
                    Btn::cb_icon(emoji::USER, "پیام به پیوی", "broadcast_msg_pv"),
                    Btn::cb_icon(emoji::USERS, "پیام به گروه ها", "broadcast_msg_group"),
                ],
                vec![
                    Btn::cb_icon(emoji::RIGHT, "فروارد پیوی", "broadcast_fwd_pv"),
                    Btn::cb_icon(emoji::RIGHT, "فروارد گروه ها", "broadcast_fwd_group"),
                ],
                vec![Btn::cb_icon(emoji::BACK, "بازگشت", back_data)],
            ];
            let html = format!(
                "<h3>{} بخش پیام همگانی</h3><p>نوع ارسال همگانی (کپی مستقیم یا فروارد با نام فرستنده) را انتخاب کنید:</p>",
                tag(emoji::CHANNEL)
            );
            if data == "cancel_input_broadcast" {
                replace_panel_msg(state, chat_id, msg_id, user_id, &html, &rows).await;
            } else {
                safe_edit_rich(state, chat_id, msg_id, &html, Some(&rows), true).await;
            }
        }
        "broadcast_msg_pv" | "broadcast_msg_group" | "broadcast_fwd_pv" | "broadcast_fwd_group" => {
            answer_callback(state, query, None, false).await;
            let (st, action_text) = match data {
                "broadcast_msg_pv" => (
                    OwnerInputState::BroadcastMsgPv,
                    "ارسال پیام به پیوی کاربران",
                ),
                "broadcast_msg_group" => {
                    (OwnerInputState::BroadcastMsgGroup, "ارسال پیام به گروه ها")
                }
                "broadcast_fwd_pv" => (
                    OwnerInputState::BroadcastFwdPv,
                    "فروارد پیام به پیوی کاربران",
                ),
                _ => (OwnerInputState::BroadcastFwdGroup, "فروارد پیام به گروه ها"),
            };
            state.owner_input_states.write().await.insert(user_id, st);
            let rows = vec![vec![Btn::cb_icon(
                emoji::CLOSE,
                "انصراف و بازگشت",
                "cancel_input_broadcast",
            )]];
            replace_panel_msg(
                state,
                chat_id,
                msg_id,
                user_id,
                &format!(
                    "<h4>{} {action_text}</h4><p>لطفا پیام یا پست مورد نظر خود را ارسال یا فروارد کنید:</p>",
                    tag(emoji::CHANNEL)
                ),
                &rows,
            )
            .await;
        }
        "owner_settings" => {
            answer_callback(state, query, None, false).await;
            let (html, rows) = settings_panel_data(state).await;
            safe_edit_rich(state, chat_id, msg_id, html, Some(&rows), true).await;
        }
        "ask_min_member" => {
            answer_callback(state, query, None, false).await;
            state
                .owner_input_states
                .write()
                .await
                .insert(user_id, OwnerInputState::SetMinMember);
            let rows = vec![vec![Btn::cb_icon(
                emoji::CLOSE,
                "انصراف و بازگشت",
                "cancel_input_min_mem",
            )]];
            replace_panel_msg(
                state,
                chat_id,
                msg_id,
                user_id,
                &format!(
                    "<h4>{} حداقل ممبر نصب</h4><p>لطفا حداقل تعداد ممبر برای نصب ربات را به عدد ارسال کنید (عدد <code>0</code> یعنی بدون محدودیت):</p>",
                    tag(emoji::USERS)
                ),
                &rows,
            )
            .await;
        }
        "cancel_input_min_mem" => {
            answer_callback(state, query, None, false).await;
            state.owner_input_states.write().await.remove(&user_id);
            let (html, rows) = settings_panel_data(state).await;
            replace_panel_msg(state, chat_id, msg_id, user_id, &html, &rows).await;
        }
        "toggle_mod_yt" | "toggle_mod_mz" | "toggle_mod_md" | "toggle_mod_cinema" => {
            answer_callback(state, query, None, false).await;
            let m = state.db.get_module_settings().await.unwrap_or_default();
            let (key, next_val) = match data {
                "toggle_mod_yt" => ("yt", !m.yt),
                "toggle_mod_mz" => ("mz", !m.mz),
                "toggle_mod_cinema" => ("cinema", !m.cinema),
                _ => ("md", !m.md),
            };
            let _ = state.db.set_module_flag(key, next_val).await;
            let (html, rows) = settings_panel_data(state).await;
            safe_edit_rich(state, chat_id, msg_id, html, Some(&rows), true).await;
        }
        "owner_fsub" => {
            answer_callback(state, query, None, false).await;
            let (html, rows) = fsub_panel_data(state).await;
            safe_edit_rich(state, chat_id, msg_id, html, Some(&rows), true).await;
        }
        "toggle_fsub_active" => {
            answer_callback(state, query, None, false).await;
            let f = state.db.get_fsub_settings().await.unwrap_or_default();
            let _ = state.db.set_fsub_active(!f.is_active).await;
            let (html, rows) = fsub_panel_data(state).await;
            safe_edit_rich(state, chat_id, msg_id, html, Some(&rows), true).await;
        }
        "add_fsub_channel" => {
            answer_callback(state, query, None, false).await;
            state.owner_input_states.write().await.insert(
                user_id,
                OwnerInputState::AddFsubChannel {
                    reply: stored_reply,
                },
            );
            let rows = vec![vec![Btn::cb_icon(
                emoji::CLOSE,
                "انصراف و بازگشت",
                "cancel_input_fsub",
            )]];
            replace_panel_msg(
                state,
                chat_id,
                msg_id,
                user_id,
                &format!(
                    "<h4>{} افزودن کانال جوین اجباری</h4><p>لطفا آیدی عددی یا یوزرنیم کانال را ارسال کنید (مثال: <code>@ChannelName</code> یا <code>-100123456789</code>):</p>",
                    tag(emoji::CHANNEL)
                ),
                &rows,
            )
            .await;
        }
        "cancel_input_fsub" => {
            answer_callback(state, query, None, false).await;
            state.owner_input_states.write().await.remove(&user_id);
            let (html, rows) = fsub_panel_data(state).await;
            replace_panel_msg(state, chat_id, msg_id, user_id, &html, &rows).await;
        }
        "del_fsub_channel" => {
            render_fsub_delete_list(state, query, chat_id, msg_id).await;
        }
        _ if data.starts_with("view_fsub_") => {
            let idx: usize = data
                .trim_start_matches("view_fsub_")
                .parse()
                .unwrap_or(usize::MAX);
            let f = state.db.get_fsub_settings().await.unwrap_or_default();
            if idx >= f.channels.len() {
                answer_callback(state, query, Some("کانال یافت نشد"), true).await;
                render_fsub_delete_list(state, query, chat_id, msg_id).await;
                return true;
            }
            answer_callback(state, query, None, false).await;
            let ch = &f.channels[idx];
            let ch_icon = tag(emoji::CHANNEL);
            let html = format!(
                r#"<h3>{ch_icon} مشخصات کانال جوین اجباری</h3>
<table bordered striped compact>
<tr><th>عنوان</th><th>مقدار</th></tr>
<tr><td><b>نام</b></td><td>{}</td></tr>
<tr><td><b>آیدی / یوزرنیم</b></td><td><code>{}</code></td></tr>
<tr><td><b>آیدی عددی</b></td><td><code>{}</code></td></tr>
<tr><td><b>لینک</b></td><td><a href="{}">مشاهده لینک</a></td></tr>
</table>"#,
                escape_html(&ch.title),
                escape_html(&ch.id),
                ch.chat_id,
                escape_html(&ch.link),
            );
            let rows = vec![
                vec![
                    Btn::cb_icon(emoji::TRASH, "حذف کانال", format!("remove_fsub_{idx}")),
                    Btn::cb_icon(emoji::EDIT, "ویرایش کانال", format!("edit_fsub_{idx}")),
                ],
                vec![Btn::cb_icon(emoji::BACK, "بازگشت", "del_fsub_channel")],
            ];
            safe_edit_rich(state, chat_id, msg_id, html, Some(&rows), true).await;
        }
        _ if data.starts_with("remove_fsub_") => {
            let idx: usize = data
                .trim_start_matches("remove_fsub_")
                .parse()
                .unwrap_or(usize::MAX);
            let mut f = state.db.get_fsub_settings().await.unwrap_or_default();
            if idx < f.channels.len() {
                let removed = f.channels.remove(idx);
                let _ = state.db.set_fsub_channels(&f.channels, None).await;
                answer_callback(
                    state,
                    query,
                    Some(&format!("کانال {} حذف شد", removed.title)),
                    true,
                )
                .await;
            } else {
                answer_callback(state, query, None, false).await;
            }
            if f.channels.is_empty() {
                let (html, rows) = fsub_panel_data(state).await;
                safe_edit_rich(state, chat_id, msg_id, html, Some(&rows), true).await;
            } else {
                render_fsub_delete_list(state, query, chat_id, msg_id).await;
            }
        }
        _ if data.starts_with("edit_fsub_") => {
            answer_callback(state, query, None, false).await;
            let idx: usize = data.trim_start_matches("edit_fsub_").parse().unwrap_or(0);
            state.owner_input_states.write().await.insert(
                user_id,
                OwnerInputState::EditFsub {
                    index: idx,
                    reply: stored_reply,
                },
            );
            let rows = vec![vec![Btn::cb_icon(
                emoji::CLOSE,
                "انصراف و بازگشت",
                "cancel_input_fsub",
            )]];
            replace_panel_msg(
                state,
                chat_id,
                msg_id,
                user_id,
                &format!(
                    "<h4>{} ویرایش کانال جوین</h4><p>لطفا آیدی عددی یا یوزرنیم <b>جدید</b> را برای جایگزینی ارسال کنید:</p>",
                    tag(emoji::EDIT)
                ),
                &rows,
            )
            .await;
        }
        "owner_limit" => {
            answer_callback(state, query, None, false).await;
            let (html, rows) = limit_panel_data(state).await;
            safe_edit_rich(state, chat_id, msg_id, html, Some(&rows), true).await;
        }
        "ask_limit_num" => {
            answer_callback(state, query, None, false).await;
            state
                .owner_input_states
                .write()
                .await
                .insert(user_id, OwnerInputState::SetLimitCount);
            let rows = vec![vec![Btn::cb_icon(
                emoji::CLOSE,
                "انصراف و بازگشت",
                "cancel_input_limit",
            )]];
            replace_panel_msg(
                state,
                chat_id,
                msg_id,
                user_id,
                &format!(
                    "<h4>{} تعیین سقف نصب</h4><p>لطفا عدد محدودیت مورد نظر را ارسال کنید (فقط عدد):</p>",
                    tag(emoji::NUM)
                ),
                &rows,
            )
            .await;
        }
        "cancel_input_limit" => {
            answer_callback(state, query, None, false).await;
            state.owner_input_states.write().await.remove(&user_id);
            let (html, rows) = limit_panel_data(state).await;
            replace_panel_msg(state, chat_id, msg_id, user_id, &html, &rows).await;
        }
        "toggle_limit_active" => {
            answer_callback(state, query, None, false).await;
            let s = state.db.get_install_settings().await.unwrap_or_default();
            let _ = state.db.set_install_limit_active(!s.limit_active).await;
            let (html, rows) = limit_panel_data(state).await;
            safe_edit_rich(state, chat_id, msg_id, html, Some(&rows), true).await;
        }
        "toggle_auto_leave" => {
            answer_callback(state, query, None, false).await;
            let s = state.db.get_install_settings().await.unwrap_or_default();
            let _ = state.db.set_install_auto_leave(!s.auto_leave).await;
            let (html, rows) = limit_panel_data(state).await;
            safe_edit_rich(state, chat_id, msg_id, html, Some(&rows), true).await;
        }
        "owner_cache" => {
            answer_callback(state, query, None, false).await;
            let (html, rows) = cache_panel_data(state, user_id).await;
            safe_edit_rich(state, chat_id, msg_id, html, Some(&rows), true).await;
        }
        "cache_set_btn" => {
            answer_callback(state, query, None, false).await;
            state
                .owner_input_states
                .write()
                .await
                .insert(user_id, OwnerInputState::SetCacheChannel { reply: stored_reply });
            let rows = vec![vec![Btn::cb_icon(
                emoji::BACK,
                "انصراف و بازگشت",
                "cancel_input_cache",
            )]];
            let hint_html = format!(
                "<h4>{} تنظیم کانال کش جهانی</h4>\
                 <p>یک کانال اختصاصی (عمومی یا خصوصی) برای ذخیره و ارسال آنی فایل‌های تلگرام معرفی کنید. ربات را پیش از ثبت در آن کانال <b>ادمین با دسترسی ارسال پیام</b> کنید.</p>\
                 <ul>\
                 <li>ارسال آیدی عددی: <code>-1001234567890</code></li>\
                 <li>ارسال یوزرنیم یا لینک: <code>@MyArchiveChannel</code> یا <code>https://t.me/c/...</code></li>\
                 <li><b>ساده‌ترین روش:</b> یک پیام از داخل خود کانال را همین‌جا فروارد کنید!</li>\
                 </ul>",
                tag(emoji::PACKAGE)
            );
            replace_panel_msg(state, chat_id, msg_id, user_id, &hint_html, &rows).await;
        }
        "cancel_input_cache" => {
            answer_callback(state, query, None, false).await;
            state.owner_input_states.write().await.remove(&user_id);
            let (html, rows) = cache_panel_data(state, user_id).await;
            replace_panel_msg(state, chat_id, msg_id, user_id, &html, &rows).await;
        }
        "cache_test_btn" => {
            let effective = state.effective_cache_chat_id().await;
            if effective == 0 {
                answer_callback(
                    state,
                    query,
                    Some("ابتدا کانال کش را تنظیم کنید."),
                    true,
                )
                .await;
                return true;
            }
            answer_callback(state, query, Some("در حال تست ارسال و حذف در کانال کش…"), false)
                .await;
            let check_res = check_and_sync_cache_channel_metadata(state, effective, user_id).await;
            match check_res {
                Ok((title, uname)) => {
                    let label = match uname {
                        Some(u) => format!("{title} (@{u})"),
                        None => title,
                    };
                    let (html, rows) = cache_panel_data_with_note(
                        state,
                        user_id,
                        Some(&format!(
                            "{} دسترسی ارسال و حذف ربات در کانال <b>{}</b> تایید شد.",
                            tag(emoji::CHECK),
                            escape_html(&label)
                        )),
                    )
                    .await;
                    safe_edit_rich(state, chat_id, msg_id, html, Some(&rows), true).await;
                }
                Err(err_msg) => {
                    delete_chat_messages(&state.bot, chat_id, &[msg_id]).await;
                    let (html, rows) = cache_panel_data_with_note(
                        state,
                        user_id,
                        Some(&format!(
                            "{} <b>تست ناموفق:</b> {}",
                            tag(emoji::WARN),
                            escape_html(&err_msg)
                        )),
                    )
                    .await;
                    if let Some(mid) =
                        safe_reply_rich(state, chat_id, stored_reply, html, Some(&rows)).await
                    {
                        track_panel_message(state, chat_id, mid, user_id, stored_reply).await;
                    }
                }
            }
        }
        "cache_disable_btn" => {
            answer_callback(state, query, Some("آرشیو در کانال کش غیرفعال شد."), false).await;
            let _ = state.db.set_media_cache_chat_id(0, None, None, user_id).await;
            state.set_archive_chat_override_cached(Some(0)).await;
            let (html, rows) = cache_panel_data_with_note(
                state,
                user_id,
                Some(&format!(
                    "{} ذخیره خودکار در کانال کش متوقف شد و فایل‌ها مستقیماً در چت ارسال می‌شوند.",
                    tag(emoji::CHECK)
                )),
            )
            .await;
            safe_edit_rich(state, chat_id, msg_id, html, Some(&rows), true).await;
        }
        "cache_reset_env_btn" => {
            answer_callback(state, query, Some("تنظیم به مقدار .env برگشت."), false).await;
            let _ = state.db.reset_media_cache_setting().await;
            state.set_archive_chat_override_cached(None).await;
            let (html, rows) = cache_panel_data_with_note(
                state,
                user_id,
                Some(&format!(
                    "{} مقدار کانال کش به پیش‌فرض فایل تنظیمات سرور (.env) بازگردانده شد.",
                    tag(emoji::REPLAY)
                )),
            )
            .await;
            safe_edit_rich(state, chat_id, msg_id, html, Some(&rows), true).await;
        }
        "cache_clear_btn" => {
            answer_callback(state, query, None, false).await;
            let rows = vec![
                vec![
                    Btn::cb_icon(emoji::TRASH, "بله، ایندکس کش پاک شود", "cache_clear_confirm"),
                    Btn::cb_icon(emoji::BACK, "انصراف", "owner_cache"),
                ],
            ];
            let html = format!(
                "<h4>{} تایید پاک‌سازی ایندکس کش</h4><p>با این کار لیست فایل‌های کش‌شده در دیتابیس (سینما، یوتیوب، ملودی و لینک مستقیم) پاک می‌شود؛ پیام‌های داخل کانال شما حذف نمی‌شوند و درخواست‌های بعدی دوباره کش می‌سازند.</p>",
                tag(emoji::WARN)
            );
            safe_edit_rich(state, chat_id, msg_id, html, Some(&rows), true).await;
        }
        "cache_clear_confirm" => {
            let (c_del, m_del) = state.db.clear_all_media_caches().await.unwrap_or((0, 0));
            answer_callback(
                state,
                query,
                Some(&format!("پاکسازی شد: {} سینما و {} مدیا", c_del, m_del)),
                false,
            )
            .await;
            let (html, rows) = cache_panel_data_with_note(
                state,
                user_id,
                Some(&format!(
                    "{} ایندکس کش پاک‌سازی شد (<code>{}</code> سینما + <code>{}</code> موزیک/مدیا).",
                    tag(emoji::CHECK),
                    c_del,
                    m_del
                )),
            )
            .await;
            safe_edit_rich(state, chat_id, msg_id, html, Some(&rows), true).await;
        }
        _ => {}
    }

    true
}

async fn resolve_user_input(client: &ferogram::Client, raw: &str) -> Option<tl::types::User> {
    if let Ok(uid) = raw.parse::<i64>() {
        fetch_single_user(client, uid.into()).await
    } else {
        fetch_single_user(client, raw.into()).await
    }
}

async fn resolve_cmd_target(
    state: &AppState,
    msg: &IncomingMessage,
    chat_id: i64,
    arg: Option<&str>,
) -> Option<tl::types::User> {
    if let Some(rid) = msg.reply_to_message_id()
        && let Ok(msgs) = state.bot.get_messages(chat_id, &[rid]).await
        && let Some(replied) = msgs.into_iter().next()
        && let Some(uid) = replied.sender_user_id()
    {
        return fetch_single_user(&state.bot, uid.into()).await;
    }
    if let Some(a) = arg {
        return resolve_user_input(&state.bot, a).await;
    }
    None
}

async fn resolve_cmd_target_id(
    state: &AppState,
    msg: &IncomingMessage,
    chat_id: i64,
    arg: Option<&str>,
) -> Option<i64> {
    if let Some(rid) = msg.reply_to_message_id()
        && let Ok(msgs) = state.bot.get_messages(chat_id, &[rid]).await
        && let Some(replied) = msgs.into_iter().next()
        && let Some(uid) = replied.sender_user_id()
    {
        return Some(uid);
    }
    if let Some(a) = arg {
        if let Ok(uid) = a.parse::<i64>() {
            return Some(uid);
        }
        return fetch_single_user(&state.bot, a.into()).await.map(|u| u.id);
    }
    None
}

async fn format_uid_list_html(
    client: &ferogram::Client,
    icon: emoji::TgIcon,
    heading: &str,
    ids: &[i64],
) -> String {
    const MAX_ROWS: usize = 80;
    let mut rows_html = String::new();
    for (idx, uid) in ids.iter().take(MAX_ROWS).enumerate() {
        let label = match fetch_single_user(client, (*uid).into()).await {
            Some(u) => user_display_mention(&u),
            None => format!("کاربر (<code>{uid}</code>)"),
        };
        rows_html.push_str(&format!(
            "<tr><td>{}</td><td>{label}</td><td><code>{uid}</code></td></tr>",
            idx + 1
        ));
    }
    let footer = if ids.len() > MAX_ROWS {
        format!(
            "<footer>نمایش {MAX_ROWS} مورد از مجموع {} کاربر</footer>",
            ids.len()
        )
    } else {
        format!("<footer>تعداد کل: {}</footer>", ids.len())
    };
    format!(
        "<h3>{} {}</h3><table bordered striped compact><tr><th>#</th><th>کاربر</th><th>آیدی</th></tr>{rows_html}</table>{footer}",
        tag(icon),
        escape_html(heading)
    )
}

async fn render_owner_list(state: &AppState, chat_id: i64, msg_id: i32) {
    let owners = state
        .db
        .get_id_list("owners", "owner_ids")
        .await
        .unwrap_or_default();
    if owners.is_empty() {
        let rows = vec![vec![Btn::cb_icon(
            emoji::BACK,
            "بازگشت",
            "back_to_owner_panel",
        )]];
        safe_edit_rich(
            state,
            chat_id,
            msg_id,
            format!(
                "<h4>{} لیست مالکین</h4><p>لیست مالکین خالی است.</p>",
                tag(emoji::CROWN)
            ),
            Some(&rows),
            true,
        )
        .await;
        return;
    }
    let mut rows = Vec::new();
    for uid in owners.iter().take(80) {
        let name = fetch_single_user(&state.bot, (*uid).into())
            .await
            .and_then(|u| u.first_name)
            .unwrap_or_else(|| format!("User ({uid})"));
        rows.push(vec![Btn::cb_icon(
            emoji::TRASH,
            name,
            format!("remove_owner_list_{uid}"),
        )]);
    }
    rows.push(vec![Btn::cb_icon(
        emoji::BACK,
        "بازگشت",
        "back_to_owner_panel",
    )]);
    safe_edit_rich(
        state,
        chat_id,
        msg_id,
        format!(
            "<h3>{} لیست مالکین ربات</h3><p>برای حذف دسترسی مالک روی نام او کلیک کنید:</p>",
            tag(emoji::CROWN)
        ),
        Some(&rows),
        true,
    )
    .await;
}

async fn render_vice_list(state: &AppState, chat_id: i64, msg_id: i32) {
    let vices = state
        .db
        .get_id_list("vices", "vice_ids")
        .await
        .unwrap_or_default();
    if vices.is_empty() {
        let rows = vec![vec![Btn::cb_icon(
            emoji::BACK,
            "بازگشت",
            "back_to_owner_panel",
        )]];
        safe_edit_rich(
            state,
            chat_id,
            msg_id,
            format!(
                "<h4>{} لیست معاونین</h4><p>لیست معاونین خالی است.</p>",
                tag(emoji::STAR)
            ),
            Some(&rows),
            true,
        )
        .await;
        return;
    }
    let mut rows = Vec::new();
    for uid in vices.iter().take(80) {
        let name = fetch_single_user(&state.bot, (*uid).into())
            .await
            .and_then(|u| u.first_name)
            .unwrap_or_else(|| format!("User ({uid})"));
        rows.push(vec![Btn::cb_icon(
            emoji::TRASH,
            name,
            format!("remove_vice_list_{uid}"),
        )]);
    }
    rows.push(vec![Btn::cb_icon(
        emoji::BACK,
        "بازگشت",
        "back_to_owner_panel",
    )]);
    safe_edit_rich(
        state,
        chat_id,
        msg_id,
        format!(
            "<h3>{} لیست معاونین ربات</h3><p>برای حذف دسترسی معاون روی نام او کلیک کنید:</p>",
            tag(emoji::STAR)
        ),
        Some(&rows),
        true,
    )
    .await;
}

async fn render_sudo_list(state: &AppState, chat_id: i64, msg_id: i32, sender_id: i64) {
    let sudoers = state
        .db
        .get_id_list("sudoers", "sudo_ids")
        .await
        .unwrap_or_default();
    let back_data = if is_vice(state, sender_id).await {
        "back_to_owner_panel"
    } else {
        "sudo_panel_home"
    };
    if sudoers.is_empty() {
        let rows = vec![vec![Btn::cb_icon(emoji::BACK, "بازگشت", back_data)]];
        safe_edit_rich(
            state,
            chat_id,
            msg_id,
            format!(
                "<h4>{} لیست سودو</h4><p>لیست سودو خالی است.</p>",
                tag(emoji::WRENCH)
            ),
            Some(&rows),
            true,
        )
        .await;
        return;
    }
    let mut rows = Vec::new();
    for uid in sudoers.iter().take(80) {
        let name = fetch_single_user(&state.bot, (*uid).into())
            .await
            .and_then(|u| u.first_name)
            .unwrap_or_else(|| format!("User ({uid})"));
        rows.push(vec![Btn::cb_icon(
            emoji::USER,
            name,
            format!("view_sudo_{uid}"),
        )]);
    }
    rows.push(vec![Btn::cb_icon(emoji::BACK, "بازگشت", back_data)]);
    safe_edit_rich(
        state,
        chat_id,
        msg_id,
        format!(
            "<h3>{} لیست سودوهای ربات</h3><p>برای مشاهده جزئیات یا مدیریت، روی نام هر کاربر کلیک کنید:</p>",
            tag(emoji::WRENCH)
        ),
        Some(&rows),
        true,
    )
    .await;
}

async fn render_fsub_delete_list(
    state: &Arc<AppState>,
    query: &CallbackQuery,
    chat_id: i64,
    msg_id: i32,
) {
    let f = state.db.get_fsub_settings().await.unwrap_or_default();
    if f.channels.is_empty() {
        answer_callback(state, query, Some("لیست کانال ها خالی است"), true).await;
        return;
    }
    answer_callback(state, query, None, false).await;
    let mut rows: Vec<Vec<Btn>> = f
        .channels
        .iter()
        .enumerate()
        .map(|(i, c)| vec![Btn::cb_icon(emoji::CHANNEL, c.title.clone(), format!("view_fsub_{i}"))])
        .collect();
    rows.push(vec![Btn::cb_icon(emoji::BACK, "بازگشت", "owner_fsub")]);
    safe_edit_rich(
        state,
        chat_id,
        msg_id,
        format!(
            "<h3>{} مدیریت کانال های جوین اجباری</h3><p>جهت مشاهده جزئیات، ویرایش یا حذف، روی نام کانال کلیک کنید:</p>",
            tag(emoji::CHANNEL)
        ),
        Some(&rows),
        true,
    )
    .await;
}

async fn process_fsub_channel_input(
    state: &Arc<AppState>,
    chat_id: i64,
    msg_reply: ReplyTarget,
    panel_reply: ReplyTarget,
    user_id: i64,
    input_data: &str,
    edit_idx: Option<usize>,
) {
    let target_peer: ferogram::PeerRef = if let Ok(cid) = input_data.parse::<i64>() {
        cid.into()
    } else {
        input_data.into()
    };

    let resolved_peer = match state.bot.resolve(target_peer).await {
        Ok(p) => p,
        Err(e) => {
            safe_reply_rich(
                state,
                chat_id,
                msg_reply,
                friendly_error(&e.to_string(), "یافتن کانال"),
                None,
            )
            .await;
            let (html, rows) = fsub_panel_data(state).await;
            if let Some(mid) =
                safe_reply_rich(state, chat_id, msg_reply, html, Some(&rows)).await
            {
                track_panel_message(state, chat_id, mid, user_id, msg_reply).await;
            }
            return;
        }
    };
    let ch_bot_id = peer_to_bot_id(&resolved_peer);
    let (title, uname, _) = get_chat_basic_info(&state.bot, ch_bot_id)
        .await
        .unwrap_or_else(|| (input_data.to_string(), None, 0));

    let invite_link = match state
        .bot
        .export_invite_link(ch_bot_id, None, None, false, None)
        .await
    {
        Ok(tl::enums::ExportedChatInvite::ChatInviteExported(inv)) => Some(inv.link),
        _ => uname.map(|u| format!("https://t.me/{u}")),
    };
    let Some(link) = invite_link else {
        safe_reply_rich(
            state,
            chat_id,
            msg_reply,
            format!(
                "<h4>{} خطا در دریافت لینک</h4><p>نتوانستم لینک دعوت کانال را بگیرم؛ مطمئن شوید ربات در کانال ادمین است.</p>",
                tag(emoji::CLOSE)
            ),
            None,
        )
        .await;
        let (html, rows) = fsub_panel_data(state).await;
        if let Some(mid) =
            safe_reply_rich(state, chat_id, msg_reply, html, Some(&rows)).await
        {
            track_panel_message(state, chat_id, mid, user_id, msg_reply).await;
        }
        return;
    };

    let new_ch = crate::db::FsubChannel {
        id: input_data.to_string(),
        chat_id: ch_bot_id,
        link,
        title: title.clone(),
    };
    let mut f = state.db.get_fsub_settings().await.unwrap_or_default();
    let notice = if let Some(idx) = edit_idx {
        if idx < f.channels.len() {
            f.channels[idx] = new_ch;
            let _ = state.db.set_fsub_channels(&f.channels, None).await;
            format!(
                "<h4>{} ویرایش کانال</h4><p>کانال <b>{}</b> با موفقیت جایگزین شد.</p>",
                tag(emoji::CHECK),
                escape_html(&title)
            )
        } else {
            format!(
                "<h4>{} خطا در ویرایش</h4><p>ایندکس کانال نامعتبر است.</p>",
                tag(emoji::CLOSE)
            )
        }
    } else {
        f.channels.push(new_ch);
        let _ = state.db.set_fsub_channels(&f.channels, Some(true)).await;
        format!(
            "<h4>{} افزودن کانال</h4><p>کانال <b>{}</b> به لیست جوین اجباری اضافه شد.</p>",
            tag(emoji::CHECK),
            escape_html(&title)
        )
    };

    let success_msg = safe_reply_rich(state, chat_id, msg_reply, notice, None).await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    if let Some(mid) = success_msg {
        delete_chat_messages(&state.bot, chat_id, &[mid]).await;
    }
    if let Some(rid) = msg_reply.message_id {
        delete_chat_messages(&state.bot, chat_id, &[rid]).await;
    }

    let (html, rows) = fsub_panel_data(state).await;
    if let Some(mid) = safe_reply_rich(state, chat_id, panel_reply, html, Some(&rows)).await {
        track_panel_message(state, chat_id, mid, user_id, panel_reply).await;
    }
}

async fn execute_broadcast(
    state: &Arc<AppState>,
    chat_id: i64,
    reply: ReplyTarget,
    src_msg_id: i32,
    user_id: i64,
    is_group: bool,
    is_fwd: bool,
) {
    let status_id = safe_reply_rich(
        state,
        chat_id,
        reply,
        format!(
            "<h4>{} عملیات همگانی</h4><p>در حال پردازش و ارسال پیام به مخاطبین… لطفا شکیبا باشید.</p>",
            tag(emoji::CHANNEL)
        ),
        None,
    )
    .await;

    let targets: Vec<i64> = if is_group {
        state.db.list_group_ids().await.unwrap_or_default()
    } else {
        state.db.list_user_ids().await.unwrap_or_default()
    };

    let mut success_count = 0usize;
    let mut error_count = 0usize;

    for target_id in targets {
        let send_once = || async {
            let opts = if is_fwd {
                ForwardOptions::default()
            } else {
                ForwardOptions {
                    drop_author: true,
                    ..Default::default()
                }
            };
            state
                .bot
                .forward_messages(target_id, &[src_msg_id], chat_id, opts)
                .await
                .map(|_| ())
        };

        match send_once().await {
            Ok(()) => success_count += 1,
            Err(ref e) => {
                if let Some(w) = flood_wait_secs(e) {
                    tokio::time::sleep(Duration::from_secs(w)).await;
                    if send_once().await.is_ok() {
                        success_count += 1;
                    } else {
                        error_count += 1;
                    }
                } else {
                    error_count += 1;
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    let result_html = format!(
        r#"<h3>{} عملیات همگانی به پایان رسید</h3>
<table bordered compact>
<tr><th>نتیجه</th><th>تعداد</th></tr>
<tr><td><b>ارسال موفق</b></td><td><code>{success_count}</code></td></tr>
<tr><td><b>ناموفق</b></td><td><code>{error_count}</code></td></tr>
</table>"#,
        tag(emoji::CHECK)
    );
    if let Some(sid) = status_id {
        safe_edit_rich(state, chat_id, sid, result_html, None, true).await;
    } else {
        safe_reply_rich(state, chat_id, reply, result_html, None).await;
    }

    if is_vice(state, user_id).await {
        let rows = owner_keyboard(state, user_id).await;
        if let Some(mid) = safe_reply_rich(
            state,
            chat_id,
            reply,
            owner_welcome_html(state, user_id).await,
            Some(&rows),
        )
        .await
        {
            track_panel_message(state, chat_id, mid, user_id, reply).await;
        }
    } else if let Some(mid) = safe_reply_rich(
        state,
        chat_id,
        reply,
        texts::sudo_welcome_html(),
        Some(&sudo_keyboard()),
    )
    .await
    {
        track_panel_message(state, chat_id, mid, user_id, reply).await;
    }
}

async fn send_active_groups_file(state: &Arc<AppState>, chat_id: i64, reply: ReplyTarget) {
    let status_id = safe_reply_rich(
        state,
        chat_id,
        reply,
        format!(
            "<h4>{} دریافت لیست گروه های فعال</h4><p>در حال آماده سازی فایل…</p>",
            tag(emoji::TIMER)
        ),
        None,
    )
    .await;

    let groups = state.db.list_groups().await.unwrap_or_default();
    if groups.is_empty() {
        let empty_html = format!(
            "<h4>{} لیست گروه های فعال</h4><p>هیچ گروه فعالی یافت نشد.</p>",
            tag(emoji::NOTE)
        );
        if let Some(sid) = status_id {
            safe_edit_rich(state, chat_id, sid, empty_html, None, true).await;
        } else {
            safe_reply_rich(state, chat_id, reply, empty_html, None).await;
        }
        return;
    }

    let mut content = String::from("========== LIST OF ACTIVE GROUPS ==========\n\n");
    let count = groups.len();
    for g in groups {
        let title = if g.title.is_empty() || g.title == "بدون نام" {
            get_chat_basic_info(&state.bot, g.id)
                .await
                .map(|(t, _, _)| t)
                .unwrap_or_else(|| String::from("بدون نام"))
        } else {
            g.title
        };
        let vices = if g.player_vices.is_empty() {
            String::from(" - [خالی]")
        } else {
            g.player_vices
                .iter()
                .map(|v| format!(" - {v}"))
                .collect::<Vec<_>>()
                .join("\n")
        };
        let admins = if g.player_admins.is_empty() {
            String::from(" - [خالی]")
        } else {
            g.player_admins
                .iter()
                .map(|a| format!(" - {a}"))
                .collect::<Vec<_>>()
                .join("\n")
        };
        content.push_str(&format!(
            "• نام گروه : {title}\n• آیدی گروه : {}\n◄ لیست معاونین پلیر :\n{vices}\n◄ لیست مدیران پلیر :\n{admins}\n\n----------------------------------------\n\n",
            g.id
        ));
    }

    let filename = format!("active_groups_{}.txt", &uuid::Uuid::new_v4().to_string()[..8]);
    let caption = format!(
        "{} <b>لیست گروه های فعال به همراه مدیران</b>\nتعداد کل: <code>{count}</code>",
        tag(emoji::FOLDER)
    );
    send_txt_bytes(
        state,
        chat_id,
        reply,
        status_id,
        &filename,
        content.into_bytes(),
        &caption,
        "ارسال لیست گروه ها",
    )
    .await;
}

async fn send_kicked_groups_file(state: &Arc<AppState>, chat_id: i64, reply: ReplyTarget) {
    let status_id = safe_reply_rich(
        state,
        chat_id,
        reply,
        format!(
            "<h4>{} دریافت لیست گروه های اخراجی</h4><p>در حال آماده سازی فایل…</p>",
            tag(emoji::TIMER)
        ),
        None,
    )
    .await;

    let kicked = state.db.list_kicked_groups().await.unwrap_or_default();
    if kicked.is_empty() {
        let empty_html = format!(
            "<h4>{} لیست گروه های اخراج شده</h4><p>هیچ گروه اخراج شده ای یافت نشد.</p>",
            tag(emoji::DOOR)
        );
        if let Some(sid) = status_id {
            safe_edit_rich(state, chat_id, sid, empty_html, None, true).await;
        } else {
            safe_reply_rich(state, chat_id, reply, empty_html, None).await;
        }
        return;
    }

    let mut content = String::from("========== LIST OF KICKED GROUPS ==========\n\n");
    let count = kicked.len();
    for g in kicked {
        let title = if g.title.is_empty() {
            "بدون نام"
        } else {
            g.title.as_str()
        };
        let dt = g
            .left_date
            .map(|d| d.to_string())
            .unwrap_or_else(|| String::from("نامشخص"));
        content.push_str(&format!(
            "• نام گروه : {title}\n• آیدی گروه : {}\n• تاریخ اخراج : {dt}\n\n----------------------------------------\n\n",
            g.id
        ));
    }

    let filename = format!("kicked_groups_{}.txt", &uuid::Uuid::new_v4().to_string()[..8]);
    let caption = format!(
        "{} <b>لیست گروه های اخراج شده</b>\nتعداد کل: <code>{count}</code>",
        tag(emoji::DOOR)
    );
    send_txt_bytes(
        state,
        chat_id,
        reply,
        status_id,
        &filename,
        content.into_bytes(),
        &caption,
        "ارسال لیست اخراجی ها",
    )
    .await;
}

#[allow(clippy::too_many_arguments)]
async fn send_txt_bytes(
    state: &AppState,
    chat_id: i64,
    reply: ReplyTarget,
    status_id: Option<i32>,
    filename: &str,
    data: Vec<u8>,
    caption_html: &str,
    ctx: &str,
) {
    match bot_api::send_document_bytes(
        &state.http,
        &state.config.bot_token,
        chat_id,
        reply,
        filename,
        data,
        Some(caption_html),
        true,
    )
    .await
    {
        Ok(_) => {
            if let Some(sid) = status_id {
                delete_chat_messages(&state.bot, chat_id, &[sid]).await;
            }
        }
        Err(e) => {
            let err_txt = friendly_error(&e.to_string(), ctx);
            if let Some(sid) = status_id {
                delete_chat_messages(&state.bot, chat_id, &[sid]).await;
            }
            safe_reply_rich(state, chat_id, reply, err_txt, None).await;
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum CacheChannelTarget {
    ChatId(i64),
    Username(String),
}

fn extract_forwarded_channel_id(msg: &IncomingMessage) -> Option<i64> {
    let tl::enums::MessageFwdHeader::MessageFwdHeader(fwd) = msg.forward_header()?;
    let peer = fwd.from_id.as_ref().or(fwd.saved_from_peer.as_ref())?;
    match peer {
        tl::enums::Peer::Channel(_) => Some(peer_to_bot_id(peer)),
        _ => None,
    }
}

fn parse_cache_channel_spec(raw: &str) -> Result<CacheChannelTarget, &'static str> {
    let s = raw.trim();
    if s.is_empty() {
        return Err("مقدار کانال خالی است.");
    }
    if let Ok(cid) = s.parse::<i64>() {
        if cid < 0 {
            return Ok(CacheChannelTarget::ChatId(cid));
        }
        return Err("آیدی عددی کانال یا سوپرگروه باید منفی باشد (مثال: -1001234567890).");
    }

    let cleaned = s
        .strip_prefix("https://")
        .or_else(|| s.strip_prefix("http://"))
        .unwrap_or(s);

    if let Some(after_tme) = cleaned
        .strip_prefix("t.me/")
        .or_else(|| cleaned.strip_prefix("telegram.me/"))
    {
        let parts: Vec<&str> = after_tme.trim_start_matches('/').split('/').collect();
        if parts.first().copied() == Some("c")
            && let Some(raw_cid) = parts.get(1)
            && !raw_cid.is_empty()
            && raw_cid.bytes().all(|b| b.is_ascii_digit())
            && let Ok(cid) = format!("-100{raw_cid}").parse::<i64>()
        {
            return Ok(CacheChannelTarget::ChatId(cid));
        }
        if let Some(first) = parts.first().copied()
            && !first.is_empty()
            && first != "+"
            && !first.starts_with("joinchat")
            && !first.starts_with('+')
        {
            let uname = first.trim_start_matches('@');
            if uname.len() >= 4
                && uname
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_')
            {
                return Ok(CacheChannelTarget::Username(format!("@{uname}")));
            }
        }
        return Err("لینک دعوت خصوصی (+) قابل استفاده نیست؛ از لینک پست کانال، آیدی عددی یا فروارد یک پیام استفاده کنید.");
    }

    let uname = s.trim_start_matches('@');
    if uname.len() >= 4
        && uname
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && uname.bytes().next().is_some_and(|b| b.is_ascii_alphabetic())
    {
        return Ok(CacheChannelTarget::Username(format!("@{uname}")));
    }

    Err("فرمت نامعتبر است؛ آیدی عددی (مثل -1001234567890)، یوزرنیم (@channel) یا یک پیام فروارد شده از کانال بفرستید.")
}

async fn check_and_sync_cache_channel_metadata(
    state: &AppState,
    ch_bot_id: i64,
    updated_by: i64,
) -> Result<(String, Option<String>), String> {
    if ch_bot_id >= 0 {
        return Err(String::from(
            "مقصد کش باید یک کانال یا سوپرگروه باشد، نه پیوی کاربر.",
        ));
    }
    let test_probe = format!("{} تست دسترسی کانال کش…", tag(emoji::CHECK));
    let sent = state
        .bot
        .send_message(ch_bot_id, InputMessage::html(&test_probe))
        .await
        .map_err(|e| format!("ربات دسترسی ارسال پیام در این کانال ندارد: {e}"))?;
    tokio::time::sleep(Duration::from_millis(180)).await;
    delete_chat_messages(&state.bot, ch_bot_id, &[sent.id()]).await;

    let (title, uname, _) = get_chat_basic_info(&state.bot, ch_bot_id)
        .await
        .unwrap_or_else(|| (format!("کانال {ch_bot_id}"), None, 0));
    state
        .db
        .set_media_cache_chat_id(ch_bot_id, Some(&title), uname.as_deref(), updated_by)
        .await
        .map_err(|e| format!("خطا در ذخیره دیتابیس: {e}"))?;
    state.set_archive_chat_override_cached(Some(ch_bot_id)).await;
    Ok((title, uname))
}

async fn verify_and_save_cache_channel(
    state: &Arc<AppState>,
    chat_id: i64,
    msg_reply: ReplyTarget,
    panel_reply: ReplyTarget,
    user_id: i64,
    target: CacheChannelTarget,
) {
    let status_id = safe_reply_rich(
        state,
        chat_id,
        msg_reply,
        format!(
            "<h4>{} بررسی کانال کش مدیا</h4><p>در حال پیدا کردن کانال و تست دسترسی ارسال فایل…</p>",
            tag(emoji::PACKAGE)
        ),
        None,
    )
    .await;

    let peer_ref: ferogram::PeerRef = match &target {
        CacheChannelTarget::ChatId(cid) => (*cid).into(),
        CacheChannelTarget::Username(u) => u.as_str().into(),
    };
    let resolved = match state.bot.resolve(peer_ref).await {
        Ok(p) => p,
        Err(e) => {
            if let Some(sid) = status_id {
                delete_chat_messages(&state.bot, chat_id, &[sid]).await;
            }
            safe_reply_rich(
                state,
                chat_id,
                msg_reply,
                friendly_error(&e.to_string(), "یافتن کانال کش"),
                None,
            )
            .await;
            let (html, rows) = cache_panel_data(state, user_id).await;
            if let Some(mid) = safe_reply_rich(state, chat_id, panel_reply, html, Some(&rows)).await
            {
                track_panel_message(state, chat_id, mid, user_id, panel_reply).await;
            }
            return;
        }
    };

    let ch_bot_id = peer_to_bot_id(&resolved);
    let check_res = check_and_sync_cache_channel_metadata(state, ch_bot_id, user_id).await;
    if let Some(sid) = status_id {
        delete_chat_messages(&state.bot, chat_id, &[sid]).await;
    }

    let note = match check_res {
        Ok((title, uname)) => {
            let label = match uname {
                Some(u) => format!("{title} (@{u})"),
                None => title,
            };
            format!(
                "{} کانال کش روی <b>{}</b> (<code>{ch_bot_id}</code>) ثبت و تایید شد.",
                tag(emoji::CHECK),
                escape_html(&label)
            )
        }
        Err(err) => {
            format!(
                "{} <b>ثبت کانال انجام نشد:</b> {}<br/>ابتدا ربات را در کانال ادمین با دسترسی ارسال پیام کنید و دوباره تلاش کنید.",
                tag(emoji::CLOSE),
                escape_html(&err)
            )
        }
    };

    let (html, rows) = cache_panel_data_with_note(state, user_id, Some(&note)).await;
    if let Some(mid) = safe_reply_rich(state, chat_id, panel_reply, html, Some(&rows)).await {
        track_panel_message(state, chat_id, mid, user_id, panel_reply).await;
    }
}

async fn cache_panel_data(state: &AppState, user_id: i64) -> (String, Vec<Vec<Btn>>) {
    cache_panel_data_with_note(state, user_id, None).await
}

async fn cache_panel_data_with_note(
    state: &AppState,
    user_id: i64,
    note_html: Option<&str>,
) -> (String, Vec<Vec<Btn>>) {
    let settings = state.db.get_media_cache_settings().await.unwrap_or_default();
    let effective = state.effective_cache_chat_id().await;
    let stats = state.db.media_cache_stats().await.unwrap_or_default();

    let (status_badge, source_label, channel_label) = match settings.archive_chat_id {
        Some(0) => (
            format!("غیرفعال {}", tag(emoji::CLOSE)),
            String::from("تغییر از پنل (خاموش)"),
            String::from("<i>ارسال مستقیم بدون آرشیو مرکزی</i>"),
        ),
        Some(cid) => {
            let title = settings
                .archive_title
                .clone()
                .unwrap_or_else(|| format!("کانال {cid}"));
            let uname_part = settings
                .archive_username
                .as_deref()
                .map(|u| format!(" (@{})", escape_html(u)))
                .unwrap_or_default();
            (
                format!("فعال {}", tag(emoji::CHECK)),
                String::from("پنل ربات (دیتابیس)"),
                format!("{}<b>{}{}</b>", "", escape_html(&title), uname_part),
            )
        }
        None if state.config.cinema_cache_chat_id != 0 => (
            format!("فعال {}", tag(emoji::CHECK)),
            String::from("فایل تنظیمات (.env)"),
            String::from("کانال تعریف‌شده در تنظیمات سرور"),
        ),
        None => (
            format!("تنظیم نشده {}", tag(emoji::WARN)),
            String::from("بدون کانال اختصاصی"),
            String::from("<i>ارسال مستقیم در خود چت درخواست‌کننده</i>"),
        ),
    };

    let back_data = if is_vice(state, user_id).await {
        "back_to_owner_panel"
    } else {
        "sudo_panel_home"
    };
    let effective_str = if effective != 0 {
        format!("<code>{effective}</code>")
    } else {
        String::from("<code>0</code>")
    };
    let total_count = stats.cinema_count + stats.media_count;
    let total_bytes = stats.cinema_bytes + stats.media_bytes;

    let note_block = note_html
        .map(|n| format!("<blockquote>{n}</blockquote>"))
        .unwrap_or_default();

    let pkg = tag(emoji::PACKAGE);
    let html = format!(
        r#"<h3>{pkg} مدیریت کانال کش مدیا و آرشیو جهانی</h3>
<p>تمامی فایل‌های ارسالی در تلگرام (سینما، یوتیوب، ملودی، موزیک و لینک مستقیم) ابتدا یک بار در این کانال ذخیره شده و برای همه گروه‌ها و پیوی‌ها در کمتر از ۱ ثانیه کپی می‌شوند.</p>
<table bordered striped compact>
<tr><th>بخش</th><th>وضعیت / مقدار</th></tr>
<tr><td><b>وضعیت آرشیو</b></td><td>{status_badge}</td></tr>
<tr><td><b>منبع تنظیم</b></td><td>{source_label}</td></tr>
<tr><td><b>کانال فعال</b></td><td>{channel_label}</td></tr>
<tr><td><b>آیدی عددی</b></td><td>{effective_str}</td></tr>
<tr><td><b>فایل‌های سینما</b></td><td><code>{}</code> ({})</td></tr>
<tr><td><b>فایل‌های موزیک/ویدیو</b></td><td><code>{}</code> ({})</td></tr>
<tr><td><b>مجموع کل آرشیو</b></td><td><code>{}</code> ({})</td></tr>
</table>{note_block}"#,
        stats.cinema_count,
        format_bytes_compact(stats.cinema_bytes),
        stats.media_count,
        format_bytes_compact(stats.media_bytes),
        total_count,
        format_bytes_compact(total_bytes),
    );

    let mut rows = vec![vec![
        Btn::cb_icon(emoji::EDIT, "تنظیم / تغییر کانال", "cache_set_btn"),
        Btn::cb_icon(emoji::SHIELD, "تست دسترسی", "cache_test_btn"),
    ]];
    if effective != 0 {
        rows.push(vec![
            Btn::cb_icon(emoji::BAN, "خاموش کردن آرشیو", "cache_disable_btn"),
            Btn::cb_icon(emoji::REPLAY, "بازگشت به env", "cache_reset_env_btn"),
        ]);
    } else if settings.archive_chat_id.is_some() {
        rows.push(vec![Btn::cb_icon(
            emoji::REPLAY,
            "بازگشت به env",
            "cache_reset_env_btn",
        )]);
    }
    rows.push(vec![
        Btn::cb_icon(emoji::TRASH, "پاکسازی ایندکس کش", "cache_clear_btn"),
        Btn::cb_icon(emoji::BACK, "بازگشت", back_data),
    ]);

    (html, rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owner_panel_regex_matches_all_submenus() {
        for cb in [
            "owner_stats",
            "owner_limit",
            "owner_fsub",
            "toggle_mod_yt",
            "broadcast_msg_pv",
            "cancel_input_fsub",
            "view_sudo_12345",
            "remove_fsub_0",
            "close_panel",
            "reopen_owner_panel",
        ] {
            assert!(OWNER_PANEL_REGEX.is_match(cb), "failed on {cb}");
        }
        assert!(TOGGLE_MOD_TXT_RE.is_match("یوتیوب روشن"));
        assert!(SET_LIMIT_TXT_RE.is_match("محدودیت 100"));
        assert!(TOGGLE_LEAVE_TXT_RE.is_match("خروج خودکار خاموش"));
    }

    #[test]
    fn panel_role_hierarchy_enforces_strict_access_and_denies_unknown() {
        assert_eq!(
            required_panel_role("promote_to_owner_123"),
            Some(PanelRoleRequired::God)
        );
        assert_eq!(
            required_panel_role("add_owner_btn"),
            Some(PanelRoleRequired::God)
        );
        assert_eq!(
            required_panel_role("owner_helpers"),
            Some(PanelRoleRequired::Owner)
        );
        assert_eq!(
            required_panel_role("view_fsub_0"),
            Some(PanelRoleRequired::Owner)
        );
        assert_eq!(
            required_panel_role("remove_fsub_1"),
            Some(PanelRoleRequired::Owner)
        );
        assert_eq!(
            required_panel_role("edit_fsub_1"),
            Some(PanelRoleRequired::Owner)
        );
        assert_eq!(
            required_panel_role("promote_to_vice_123"),
            Some(PanelRoleRequired::Owner)
        );
        assert_eq!(
            required_panel_role("owner_limit"),
            Some(PanelRoleRequired::Owner)
        );
        assert_eq!(
            required_panel_role("owner_settings"),
            Some(PanelRoleRequired::Vice)
        );
        assert_eq!(
            required_panel_role("owner_stats"),
            Some(PanelRoleRequired::Sudo)
        );
        assert_eq!(
            required_panel_role("reopen_owner_panel"),
            Some(PanelRoleRequired::Sudo)
        );
        assert_eq!(required_panel_role("unrecognized_future_cb"), None);
    }

    #[test]
    fn cache_panel_callbacks_and_text_commands_covered() {
        for cb in [
            "owner_cache",
            "cache_set_btn",
            "cache_test_btn",
            "cache_clear_btn",
            "cache_clear_confirm",
            "cache_reset_env_btn",
            "cache_disable_btn",
        ] {
            assert!(OWNER_PANEL_REGEX.is_match(cb), "missing OWNER_PANEL_REGEX match: {cb}");
            assert_eq!(
                required_panel_role(cb),
                Some(PanelRoleRequired::Sudo),
                "expected Sudo access (Sudo+Vice+Owner+God) on {cb}"
            );
        }
        assert!(SET_CACHE_TXT_RE.is_match("تنظیم کانال کش -1001234567890"));
        assert!(SET_CACHE_TXT_RE.is_match("کانال کش @spectordev_archive"));
        assert!(SET_CACHE_TXT_RE.is_match("تنظیم کانال کش"));
    }

    #[test]
    fn parse_cache_channel_spec_handles_ids_links_and_rejects_private_invites() {
        assert_eq!(
            parse_cache_channel_spec("-1001234567890"),
            Ok(CacheChannelTarget::ChatId(-1001234567890))
        );
        assert_eq!(
            parse_cache_channel_spec("https://t.me/c/1987654321/42"),
            Ok(CacheChannelTarget::ChatId(-1001987654321))
        );
        assert_eq!(
            parse_cache_channel_spec("@spector_archive"),
            Ok(CacheChannelTarget::Username(String::from("@spector_archive")))
        );
        assert_eq!(
            parse_cache_channel_spec("https://t.me/spector_archive/15"),
            Ok(CacheChannelTarget::Username(String::from("@spector_archive")))
        );
        assert!(parse_cache_channel_spec("12345678").is_err());
        assert!(parse_cache_channel_spec("https://t.me/+AbCdEfGh").is_err());
        assert!(parse_cache_channel_spec("   ").is_err());
    }
}
