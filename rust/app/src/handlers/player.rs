use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use ferogram::{
    media::MediaQuality,
    participants::ParticipantStatus,
    tl,
    update::{CallbackQuery, IncomingMessage, ParticipantUpdate},
};
use regex::Regex;

use crate::bot_api::{ReplyTarget, strip_rich_to_plain};
use crate::db::{GroupDoc, QueueItem};
use crate::emoji::{self, tag};
use crate::format::{
    friendly_error, get_readable_file_size, html_mention, peer_to_bot_id, tehran_now,
};
use crate::handlers::{controls, owner};
use crate::markups::{Btn, add_helper_rows, player_rows, pv_back_rows, start_menu_rows};
use crate::media;
use crate::state::{AppState, PlaybackState, SetupCoverEntry, TelegramFileSource, now_unix_f64};
use crate::telegram_helpers::{
    acquire_or_reuse_video_permit, answer_callback, check_join_status, delete_chat_messages,
    ensure_helper_ready, fetch_single_user, get_chat_basic_info, has_group_player_permission,
    inspect_channel_member, join_assistant_to_chat, next_run_id, play_with_retry_at_profile,
    promote_helper_member, resolve_helper_user, safe_edit_markup, safe_edit_rich, safe_reply_rich,
    safe_send_rich, send_player_panel, spawn_panel_progress_updater, unban_helper_if_banned,
    user_display_mention,
};
use crate::texts;

static INSTALL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[/]?(نصب|nasb)$").unwrap());
static CONFIG_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(پیکربندی|Config Player)$").unwrap());
static PROMOTE_VICE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(ارتقا معاون پلیر|SetDeputy Player)").unwrap());
static DEMOTE_VICE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(عزل معاون پلیر|RemDeputy Player)").unwrap());
static LIST_VICE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(لیست معاون پلیر|ListDeputy Player)$").unwrap());
static CLEAR_VICE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(پاکسازی لیست معاون پلیر|ClearListDeputy Player)$").unwrap());
static PROMOTE_PLAYER_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(ارتقا مقام پلیر|Promote Player)").unwrap());
static DEMOTE_PLAYER_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(عزل مقام پلیر|Demote Player)").unwrap());
static LIST_PLAYER_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(لیست مدیران|ListAdmin Player)$").unwrap());
static CLEAR_PLAYER_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(پاکسازی لیست مدیران|ClearListAdmin Player)$").unwrap());
static PLAY_MEDIA_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(پخش|play)$").unwrap());
static PLAYER_CB_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(pause|resume|stop|close|vup|vdown|mute|unmute|rw10|fw10|rw30|fw30|rw60|fw60|rw300|fw300|replay|looptoggle|skip)_(-?\d+)$").unwrap()
});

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

    if msg.is_private() && (text == "/start" || text.starts_with("/start ")) {
        let sender = msg.sender_user().await.ok().flatten();
        let first_name = sender.as_ref().and_then(|u| u.first_name());
        let username = sender.as_ref().and_then(|u| u.username());
        let _ = state.db.upsert_user(user_id, first_name, username).await;

        let mention = html_mention(user_id, first_name.unwrap_or("کاربر"));
        let bot_username = state
            .bot_user()
            .await
            .and_then(|u| u.username)
            .unwrap_or_default();
        let rows = start_menu_rows(&bot_username, &state.config);
        safe_reply_rich(
            state,
            chat_id,
            reply,
            texts::format_start_text(&mention),
            Some(&rows),
        )
        .await;
        return true;
    }

    if text == "تنظیم" && user_id == state.config.sudo_id && msg.is_reply() {
        handle_setup_cover(state, msg, chat_id).await;
        return true;
    }

    if !msg.is_any_group() {
        return false;
    }

    if INSTALL_RE.is_match(text) {
        handle_install(state, msg, chat_id, user_id).await;
        return true;
    }
    if CONFIG_RE.is_match(text) {
        handle_config_player(state, msg, chat_id, user_id).await;
        return true;
    }
    if PROMOTE_VICE_RE.is_match(text) {
        handle_promote_vice(state, msg, chat_id, user_id).await;
        return true;
    }
    if DEMOTE_VICE_RE.is_match(text) {
        handle_demote_vice(state, msg, chat_id, user_id).await;
        return true;
    }
    if LIST_VICE_RE.is_match(text) {
        handle_list_vice(state, msg, chat_id, user_id).await;
        return true;
    }
    if CLEAR_VICE_RE.is_match(text) {
        handle_clear_vice(state, msg, chat_id, user_id).await;
        return true;
    }
    if PROMOTE_PLAYER_RE.is_match(text) {
        handle_promote_player(state, msg, chat_id, user_id).await;
        return true;
    }
    if DEMOTE_PLAYER_RE.is_match(text) {
        handle_demote_player(state, msg, chat_id, user_id).await;
        return true;
    }
    if LIST_PLAYER_RE.is_match(text) {
        handle_list_player_admins(state, msg, chat_id, user_id).await;
        return true;
    }
    if CLEAR_PLAYER_RE.is_match(text) {
        handle_clear_player_admins(state, msg, chat_id, user_id).await;
        return true;
    }
    if PLAY_MEDIA_RE.is_match(text) {
        if msg.is_reply() {
            handle_play_media(state, msg, chat_id, user_id).await;
            return true;
        }
        if state.db.is_group_installed(chat_id).await {
            let music = tag(emoji::MUSIC);
            safe_reply_rich(
                state,
                chat_id,
                reply,
                format!("<h4>{music} راهنمای پخش</h4><p>برای پخش فایل تلگرامی، روی فایل صوتی یا ویدیویی <b>ریپلای</b> بزنید و <code>پخش</code> را ارسال کنید؛ یا نام آهنگ را بنویسید، مثلاً: <code>پخش نام آهنگ</code></p>"),
                None,
            )
            .await;
            return true;
        }
    }

    false
}

pub async fn handle_callback(state: &Arc<AppState>, query: &CallbackQuery) -> bool {
    let Some(data) = query.data() else {
        return false;
    };

    if matches!(data, "more_info" | "why_us" | "help" | "back_to_start") {
        let Some(chat_id) = query.chat_peer.as_ref().map(peer_to_bot_id) else {
            return false;
        };
        let Some(msg_id) = query.message_id else {
            return true;
        };
        answer_callback(state, query, None, false).await;
        match data {
            "more_info" => {
                safe_edit_rich(
                    state,
                    chat_id,
                    msg_id,
                    texts::more_info_html(),
                    Some(&pv_back_rows()),
                    true,
                )
                .await;
            }
            "why_us" => {
                safe_edit_rich(
                    state,
                    chat_id,
                    msg_id,
                    texts::why_us_html(),
                    Some(&pv_back_rows()),
                    true,
                )
                .await;
            }
            "help" => {
                safe_edit_rich(
                    state,
                    chat_id,
                    msg_id,
                    texts::help_text_html(),
                    Some(&pv_back_rows()),
                    true,
                )
                .await;
            }
            "back_to_start" => {
                let user_mention = match fetch_single_user(&state.bot, query.user_id.into()).await {
                    Some(u) => user_display_mention(&u),
                    None => html_mention(query.user_id, "کاربر"),
                };
                let bot_username = state
                    .bot_user()
                    .await
                    .and_then(|u| u.username)
                    .unwrap_or_default();
                let rows = start_menu_rows(&bot_username, &state.config);
                safe_edit_rich(
                    state,
                    chat_id,
                    msg_id,
                    texts::format_start_text(&user_mention),
                    Some(&rows),
                    true,
                )
                .await;
            }
            _ => {}
        }
        return true;
    }

    if data == "cancel_set" || data.starts_with("cnf_set_") {
        if query.user_id != state.config.sudo_id {
            answer_callback(state, query, Some("⛔ شما دسترسی ندارید."), true).await;
            return true;
        }
        let Some(chat_id) = query.chat_peer.as_ref().map(peer_to_bot_id) else {
            return true;
        };
        let Some(msg_id) = query.message_id else {
            return true;
        };
        if data == "cancel_set" {
            answer_callback(state, query, None, false).await;
            let close = tag(emoji::CLOSE);
            safe_edit_rich(
                state,
                chat_id,
                msg_id,
                format!("<h4>{close} عملیات لغو شد</h4><p>تغییری در کاور پیش فرض ایجاد نگردید.</p>"),
                None,
                true,
            )
            .await;
            return true;
        }
        let cache_id = data.trim_start_matches("cnf_set_");
        let entry = state.setup_cache.write().await.remove(cache_id);
        let Some(entry) = entry else {
            answer_callback(
                state,
                query,
                Some("❌ زمان اعتبار این دکمه تمام شده است. لطفاً دوباره تلاش کنید."),
                true,
            )
            .await;
            delete_chat_messages(&state.bot, chat_id, &[msg_id]).await;
            return true;
        };
        let ext = entry
            .local_path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("jpg");
        let final_path = state.config.assets_dir.join(format!("global_cover.{ext}"));
        let _ = tokio::fs::create_dir_all(&state.config.assets_dir).await;
        if let Err(e) = tokio::fs::rename(&entry.local_path, &final_path).await {
            let _ = tokio::fs::copy(&entry.local_path, &final_path).await;
            let _ = tokio::fs::remove_file(&entry.local_path).await;
            tracing::debug!("cover rename fallback after {e}");
        }
        let lp = final_path.to_string_lossy().to_string();
        if let Err(e) = state
            .db
            .set_global_cover(&entry.media_type, None, Some(&lp))
            .await
        {
            safe_edit_rich(
                state,
                chat_id,
                msg_id,
                friendly_error(&e.to_string(), "ذخیره کاور"),
                None,
                true,
            )
            .await;
        } else {
            let check = tag(emoji::CHECK);
            safe_edit_rich(
                state,
                chat_id,
                msg_id,
                format!("<h4>{check} کاور جایگزین شد</h4><p>رسانه جدید با موفقیت به عنوان کاور پیش فرض ذخیره شد.</p>"),
                None,
                true,
            )
            .await;
        }
        answer_callback(state, query, None, false).await;
        return true;
    }

    if data == "add_helper" {
        handle_add_helper_cb(state, query).await;
        return true;
    }

    if let Some(caps) = PLAYER_CB_RE.captures(data) {
        let action = &caps[1];
        let chat_id: i64 = caps[2].parse().unwrap_or(0);
        handle_player_cb(state, query, action, chat_id).await;
        return true;
    }

    false
}

pub async fn handle_participant_update(state: &Arc<AppState>, upd: &ParticipantUpdate) {
    let Some(bot_id) = state.bot_user().await.map(|u| u.id) else {
        return;
    };
    if upd.user_id != bot_id {
        return;
    }
    let chat_id = if upd.is_channel {
        -(1_000_000_000_000 + upd.chat_id)
    } else {
        -upd.chat_id
    };

    let is_left = matches!(
        &upd.new_channel_participant,
        Some(tl::enums::ChannelParticipant::Left(_) | tl::enums::ChannelParticipant::Banned(_))
    ) || (!upd.is_channel && upd.new_participant.is_none());

    if is_left {
        let title = get_chat_basic_info(&state.bot, chat_id)
            .await
            .map(|(t, _, _)| t)
            .unwrap_or_else(|| chat_id.to_string());
        let _ = state.db.delete_group(chat_id).await;
        let _ = state.db.record_kicked_group(chat_id, &title).await;
        let removed_playback = {
            let lock = state.chat_lock(chat_id).await;
            let _guard = lock.lock().await;
            state.call_tokens.write().await.remove(&chat_id);
            let calls = state.calls_for_chat(chat_id).await;
            let removed = { state.current_playing.write().await.remove(&chat_id) };
            let _ = tokio::time::timeout(Duration::from_secs(10), calls.leave(chat_id)).await;
            removed
        };
        if let Some(d) = removed_playback
            && !d.path.is_empty()
            && Path::new(&d.path).exists()
        {
            let _ = tokio::fs::remove_file(&d.path).await;
        }
        if let Some(bot_info) = state.bot_user().await {
            let log_msg = texts::format_left_log_text(
                &tehran_now(),
                &title,
                chat_id,
                bot_info.first_name.as_deref().unwrap_or("Bot"),
                bot_info.id,
                &bot_info
                    .username
                    .as_deref()
                    .map(|u| format!("@{u}"))
                    .unwrap_or_default(),
            );
            let _ = safe_send_rich(state, state.config.log_group_id, log_msg, None).await;
        }
        return;
    }

    if state.db.is_group_installed(chat_id).await {
        return;
    }
    if let Ok(settings) = state.db.get_install_settings().await
        && settings.auto_leave
        && settings.limit_active
    {
        let current_count = state.db.count_groups().await.unwrap_or(0) as i64;
        if current_count >= settings.limit_count {
            let warn = tag(emoji::WARN);
            let txt = format!(
                "<h4>{warn} تکمیل ظرفیت نصب</h4><p>ربات به سقف نصب (<b>{}</b> گروه) رسیده است و امکان فعالیت در گروه جدید وجود ندارد.</p>",
                settings.limit_count
            );
            let _ = safe_send_rich(state, chat_id, txt, None).await;
            let _ = state.bot.leave_chat(chat_id).await;
        }
    }
}

async fn handle_install(state: &Arc<AppState>, msg: &IncomingMessage, chat_id: i64, user_id: i64) {
    let reply = ReplyTarget::from_msg(msg);
    let lock = tag(emoji::LOCK);
    let err_html = format!("<h4>{lock} نیاز به دسترسی کامل</h4><p>مدیران و مالکین محترم، ربات دسترسی کامل ندارد؛ لطفاً پس از <b>فول ادمین</b> کردن، دوباره دستور <code>نصب</code> را ارسال کنید.</p>");
    let bot_id = state.bot_user().await.map(|u| u.id).unwrap_or(0);
    match inspect_channel_member(&state.bot, chat_id, bot_id).await {
        Ok(perms) => {
            if !(perms.is_admin
                && perms.can_manage_chat
                && perms.can_delete_messages
                && perms.can_manage_video_chats
                && perms.can_invite_users
                && perms.can_promote_members)
            {
                safe_reply_rich(state, chat_id, reply, err_html, None).await;
                return;
            }
        }
        Err(_) => {
            safe_reply_rich(state, chat_id, reply, err_html, None).await;
            return;
        }
    }

    if state.db.is_group_installed(chat_id).await {
        let check = tag(emoji::CHECK);
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!("<h4>{check} وضعیت نصب</h4><p>این ربات از قبل در گروه شما نصب شده است.</p>"),
            None,
        )
        .await;
        return;
    }

    if let Ok(settings) = state.db.get_install_settings().await
        && settings.limit_active
    {
        let count = state.db.count_groups().await.unwrap_or(0) as i64;
        if count >= settings.limit_count {
            let warn = tag(emoji::WARN);
            safe_reply_rich(
                state,
                chat_id,
                reply,
                format!("<h4>{warn} تکمیل ظرفیت نصب</h4><p>ربات به سقف مجاز نصب گروه رسیده است و در حال حاضر امکان نصب جدید وجود ندارد.</p>"),
                None,
            )
            .await;
            let _ = state.bot.leave_chat(chat_id).await;
            return;
        }
    }

    let (title, _, members_count) = get_chat_basic_info(&state.bot, chat_id)
        .await
        .unwrap_or_else(|| (chat_id.to_string(), None, 0));

    let min_limit = state.db.get_min_member_limit().await.unwrap_or(0);
    if min_limit > 0 && i64::from(members_count) < min_limit {
        let users = tag(emoji::USERS);
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!(
                "<h4>{users} حداقل تعداد عضو</h4><p>متأسفانه امکان نصب در گروه های زیر <b>{min_limit}</b> عضو فعال نیست.</p>"
            ),
            None,
        )
        .await;
        let _ = state.bot.leave_chat(chat_id).await;
        return;
    }

    let mut admin_ids = Vec::new();
    let mut owner_user: Option<tl::types::User> = None;
    if let Ok(admins) = state.bot.get_chat_administrators(chat_id).await {
        for m in admins {
            if !m.user.bot && !m.user.deleted && !admin_ids.contains(&m.user.id) {
                admin_ids.push(m.user.id);
            }
            if m.status == ParticipantStatus::Creator {
                owner_user = Some(m.user.clone());
            }
        }
    }
    if !admin_ids.contains(&user_id) {
        admin_ids.push(user_id);
    }

    let owner_name = owner_user
        .as_ref()
        .map(user_display_mention)
        .unwrap_or_else(|| String::from("پیدا نشد"));
    let owner_id_num = owner_user.as_ref().map(|u| u.id).unwrap_or(0);
    let owner_username = owner_user
        .as_ref()
        .and_then(|u| u.username.as_deref())
        .map(|u| format!("@{u}"))
        .unwrap_or_else(|| String::from("ندارد"));

    let install_text = texts::format_install_success_text(
        &title,
        chat_id,
        &owner_name,
        owner_id_num,
        &owner_username,
    );
    let support_btn = vec![vec![
        Btn::url_icon(emoji::CHAT, "پشتیبانی", state.config.support_group_url.clone()),
        Btn::copy_icon(emoji::CLIP, "کپی شناسه گروه", chat_id.to_string()),
    ]];
    safe_reply_rich(state, chat_id, reply, install_text, Some(&support_btn)).await;

    let _ = state
        .db
        .insert_group(&GroupDoc {
            id: chat_id,
            title: title.clone(),
            queue_mode: false,
            queue: Vec::new(),
            player_admins: admin_ids,
            player_vices: Vec::new(),
            voice_stats: Default::default(),
            preferred_helper_id: None,
            ..Default::default()
        })
        .await;

    if let Some(bot_info) = state.bot_user().await {
        let invite_link = match state
            .bot
            .export_invite_link(chat_id, None, None, false, None)
            .await
        {
            Ok(tl::enums::ExportedChatInvite::ChatInviteExported(inv)) => inv.link,
            _ => String::from("لینک موجود نیست"),
        };
        let sender = msg.sender_user().await.ok().flatten();
        let user_name = sender
            .as_ref()
            .and_then(|u| u.first_name())
            .unwrap_or("کاربر");
        let user_username = sender
            .as_ref()
            .and_then(|u| u.username())
            .map(|u| format!("@{u}"))
            .unwrap_or_else(|| String::from("ندارد"));
        let log_msg = texts::format_log_text(
            &tehran_now(),
            &title,
            chat_id,
            &invite_link,
            user_name,
            &user_username,
            user_id,
            bot_info.first_name.as_deref().unwrap_or("Bot"),
            bot_info.id,
            &bot_info
                .username
                .as_deref()
                .map(|u| format!("@{u}"))
                .unwrap_or_default(),
        );
        let _ = safe_send_rich(state, state.config.log_group_id, log_msg, None).await;
    }
}

async fn handle_config_player(
    state: &Arc<AppState>,
    msg: &IncomingMessage,
    chat_id: i64,
    user_id: i64,
) {
    let reply = ReplyTarget::from_msg(msg);
    let mut owner_user = None;
    if !owner::is_sudo(state, user_id).await {
        let Ok(mem) = inspect_channel_member(&state.bot, chat_id, user_id).await else {
            return;
        };
        if !mem.is_creator {
            return;
        }
        owner_user = fetch_single_user(&state.bot, user_id.into()).await;
    } else if let Ok(admins) = state.bot.get_chat_administrators(chat_id).await {
        for m in admins {
            if m.status == ParticipantStatus::Creator {
                owner_user = Some(m.user);
                break;
            }
        }
    }
    if owner_user.is_none() {
        owner_user = fetch_single_user(&state.bot, user_id.into()).await;
    }
    let Some(owner_u) = owner_user else {
        return;
    };

    let mut admin_ids = Vec::new();
    let mut admin_mentions = Vec::new();
    if let Ok(admins) = state.bot.get_chat_administrators(chat_id).await {
        for m in admins {
            if !m.user.bot && !m.user.deleted && !admin_ids.contains(&m.user.id) {
                admin_ids.push(m.user.id);
                if m.status != ParticipantStatus::Creator {
                    admin_mentions.push(user_display_mention(&m.user));
                }
            }
        }
    }
    if !admin_ids.contains(&owner_u.id) {
        admin_ids.push(owner_u.id);
    }

    let _ = state
        .db
        .update_group_roles(chat_id, Some(&admin_ids), None)
        .await;

    let sender_mention = fetch_single_user(&state.bot, user_id.into())
        .await
        .map(|u| user_display_mention(&u))
        .unwrap_or_else(|| html_mention(user_id, "کاربر"));
    let owner_mention = user_display_mention(&owner_u);
    let html = texts::config_player_html(&owner_mention, &admin_mentions, &sender_mention);
    safe_reply_rich(state, chat_id, reply, html, None).await;
}

async fn extract_target_user(
    state: &AppState,
    msg: &IncomingMessage,
    chat_id: i64,
    prefix: &Regex,
) -> Option<tl::types::User> {
    if let Some(rid) = msg.reply_to_message_id()
        && let Ok(msgs) = state.bot.get_messages(chat_id, &[rid]).await
        && let Some(replied) = msgs.into_iter().next()
        && let Some(uid) = replied.sender_user_id()
    {
        return fetch_single_user(&state.bot, uid.into()).await;
    }
    let text = msg.text().unwrap_or("").trim();
    let rest = prefix.replace(text, "").trim().to_string();
    if let Some(token) = rest.split_whitespace().next() {
        if let Ok(uid) = token.parse::<i64>() {
            return fetch_single_user(&state.bot, uid.into()).await;
        }
        return fetch_single_user(&state.bot, token.into()).await;
    }
    None
}

async fn is_group_creator_or_sudo(state: &AppState, chat_id: i64, user_id: i64) -> bool {
    if owner::is_sudo(state, user_id).await {
        return true;
    }
    inspect_channel_member(&state.bot, chat_id, user_id)
        .await
        .is_ok_and(|m| m.is_creator)
}

async fn handle_promote_vice(state: &AppState, msg: &IncomingMessage, chat_id: i64, user_id: i64) {
    let reply = ReplyTarget::from_msg(msg);
    let Ok(Some(group_data)) = state.db.get_group(chat_id).await else {
        return;
    };
    if !is_group_creator_or_sudo(state, chat_id, user_id).await {
        return;
    }
    let Some(target) = extract_target_user(state, msg, chat_id, &PROMOTE_VICE_RE).await else {
        let user_ic = tag(emoji::USER);
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!("<h4>{user_ic} کاربر مشخص نشد</h4><p>لطفاً روی پیام کاربر مورد نظر <b>ریپلای</b> بزنید یا یوزرنیم / آیدی عددی او را بعد از دستور بنویسید.</p>"),
            None,
        )
        .await;
        return;
    };
    let bot_id = state.bot_user().await.map(|u| u.id).unwrap_or(0);
    if target.id == bot_id {
        let ban = tag(emoji::BAN);
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!("<h4>{ban} عملیات نامعتبر</h4><p>نمی توانید خود ربات را ارتقا دهید.</p>"),
            None,
        )
        .await;
        return;
    }
    if inspect_channel_member(&state.bot, chat_id, target.id)
        .await
        .is_ok_and(|m| m.is_creator)
    {
        let crown = tag(emoji::CROWN);
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!("<h4>{crown} مالک گروه</h4><p>مالک گروه بالاترین سطح دسترسی را دارد و نیازی به ارتقا ندارد.</p>"),
            None,
        )
        .await;
        return;
    }

    let mut vices = group_data.player_vices;
    let mut admins = group_data.player_admins;
    if !vices.contains(&target.id) {
        vices.push(target.id);
    }
    if !admins.contains(&target.id) {
        admins.push(target.id);
    }
    let _ = state
        .db
        .update_group_roles(chat_id, Some(&admins), Some(&vices))
        .await;

    let t_mention = user_display_mention(&target);
    let s_mention = html_mention(user_id, "کاربر");
    let star = tag(emoji::STAR);
    let html = format!(
        "<h4>{star} ارتقا به معاون پلیر</h4>\
         <table bordered compact>\
           <tr><th>کاربر</th><td>{t_mention}</td></tr>\
           <tr><th>توسط</th><td>{s_mention}</td></tr>\
         </table>"
    );
    safe_reply_rich(state, chat_id, reply, html, None).await;
}

async fn handle_demote_vice(state: &AppState, msg: &IncomingMessage, chat_id: i64, user_id: i64) {
    let reply = ReplyTarget::from_msg(msg);
    let Ok(Some(group_data)) = state.db.get_group(chat_id).await else {
        return;
    };
    if !is_group_creator_or_sudo(state, chat_id, user_id).await {
        return;
    }
    let Some(target) = extract_target_user(state, msg, chat_id, &DEMOTE_VICE_RE).await else {
        let user_ic = tag(emoji::USER);
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!("<h4>{user_ic} کاربر مشخص نشد</h4><p>لطفاً روی پیام کاربر مورد نظر <b>ریپلای</b> بزنید یا یوزرنیم / آیدی عددی او را بعد از دستور بنویسید.</p>"),
            None,
        )
        .await;
        return;
    };
    let bot_id = state.bot_user().await.map(|u| u.id).unwrap_or(0);
    if target.id == bot_id {
        let ban = tag(emoji::BAN);
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!("<h4>{ban} عملیات نامعتبر</h4><p>نمی توانید ربات را عزل کنید.</p>"),
            None,
        )
        .await;
        return;
    }
    if owner::is_sudo(state, target.id).await {
        let lock = tag(emoji::LOCK);
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!("<h4>{lock} مقام دار ربات</h4><p>این کاربر از مقام داران ربات است و امکان عزل او وجود ندارد.</p>"),
            None,
        )
        .await;
        return;
    }
    if inspect_channel_member(&state.bot, chat_id, target.id)
        .await
        .is_ok_and(|m| m.is_creator)
    {
        let crown = tag(emoji::CROWN);
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!("<h4>{crown} مالک گروه</h4><p>امکان عزل مالک گروه وجود ندارد.</p>"),
            None,
        )
        .await;
        return;
    }

    let mut vices = group_data.player_vices;
    let mut admins = group_data.player_admins;
    if vices.contains(&target.id) {
        vices.retain(|&id| id != target.id);
        admins.retain(|&id| id != target.id);
        let _ = state
            .db
            .update_group_roles(chat_id, Some(&admins), Some(&vices))
            .await;
        let t_mention = user_display_mention(&target);
        let s_mention = html_mention(user_id, "کاربر");
        let down = tag(emoji::DOWN);
        let html = format!(
            "<h4>{down} عزل معاون پلیر</h4>\
             <table bordered compact>\
               <tr><th>کاربر</th><td>{t_mention}</td></tr>\
               <tr><th>توسط</th><td>{s_mention}</td></tr>\
             </table>"
        );
        safe_reply_rich(state, chat_id, reply, html, None).await;
    } else {
        let info = tag(emoji::INFO);
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!("<h4>{info} نتیجه بررسی</h4><p>این کاربر در لیست معاونین پلیر نیست.</p>"),
            None,
        )
        .await;
    }
}

async fn handle_list_vice(state: &AppState, msg: &IncomingMessage, chat_id: i64, user_id: i64) {
    let reply = ReplyTarget::from_msg(msg);
    let Ok(Some(group_data)) = state.db.get_group(chat_id).await else {
        return;
    };
    if !is_group_creator_or_sudo(state, chat_id, user_id).await {
        return;
    }
    if group_data.player_vices.is_empty() {
        let clip = tag(emoji::CLIP);
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!("<h4>{clip} معاونین پلیر</h4><p>لیست معاونین پلیر خالی است.</p>"),
            None,
        )
        .await;
        return;
    }
    let mut rows_html = String::new();
    for (idx, uid) in group_data.player_vices.iter().enumerate() {
        let label = match fetch_single_user(&state.bot, (*uid).into()).await {
            Some(u) => user_display_mention(&u),
            None => format!("کاربر (<code>{uid}</code>)"),
        };
        rows_html.push_str(&format!(
            "<tr><td>{}</td><td>{label}</td><td><code>{uid}</code></td></tr>",
            idx + 1
        ));
    }
    let clip = tag(emoji::CLIP);
    let html = format!(
        "<h4>{clip} لیست معاونین پلیر</h4>\
         <table bordered striped compact>\
           <tr><th>#</th><th>نام</th><th>آیدی</th></tr>\
           {rows_html}\
         </table>"
    );
    safe_reply_rich(state, chat_id, reply, html, None).await;
}

async fn handle_clear_vice(state: &AppState, msg: &IncomingMessage, chat_id: i64, user_id: i64) {
    let reply = ReplyTarget::from_msg(msg);
    let Ok(Some(group_data)) = state.db.get_group(chat_id).await else {
        return;
    };
    if !is_group_creator_or_sudo(state, chat_id, user_id).await {
        return;
    }
    if group_data.player_vices.is_empty() {
        let clip = tag(emoji::CLIP);
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!("<h4>{clip} پاک سازی معاونین</h4><p>لیست معاونین پلیر از قبل خالی است.</p>"),
            None,
        )
        .await;
        return;
    }
    let vice_set: HashSet<i64> = group_data.player_vices.into_iter().collect();
    let remaining_admins: Vec<i64> = group_data
        .player_admins
        .into_iter()
        .filter(|uid| !vice_set.contains(uid))
        .collect();
    let _ = state
        .db
        .update_group_roles(chat_id, Some(&remaining_admins), Some(&[]))
        .await;
    let s_mention = html_mention(user_id, "کاربر");
    let trash = tag(emoji::TRASH);
    safe_reply_rich(
        state,
        chat_id,
        reply,
        format!("<h4>{trash} پاک سازی معاونین</h4><p>لیست معاونین پلیر توسط {s_mention} پاک سازی شد.</p>"),
        None,
    )
    .await;
}

async fn handle_promote_player(
    state: &AppState,
    msg: &IncomingMessage,
    chat_id: i64,
    user_id: i64,
) {
    let reply = ReplyTarget::from_msg(msg);
    let Ok(Some(group_data)) = state.db.get_group(chat_id).await else {
        return;
    };
    let is_vice = group_data.player_vices.contains(&user_id);
    if !is_vice && !is_group_creator_or_sudo(state, chat_id, user_id).await {
        return;
    }
    let Some(target) = extract_target_user(state, msg, chat_id, &PROMOTE_PLAYER_RE).await else {
        let user_ic = tag(emoji::USER);
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!("<h4>{user_ic} کاربر مشخص نشد</h4><p>لطفاً روی پیام کاربر مورد نظر <b>ریپلای</b> بزنید یا یوزرنیم / آیدی عددی او را بعد از دستور بنویسید.</p>"),
            None,
        )
        .await;
        return;
    };
    let bot_id = state.bot_user().await.map(|u| u.id).unwrap_or(0);
    if target.id == bot_id {
        let ban = tag(emoji::BAN);
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!("<h4>{ban} عملیات نامعتبر</h4><p>نمی توانید خود ربات را ارتقا دهید.</p>"),
            None,
        )
        .await;
        return;
    }
    if inspect_channel_member(&state.bot, chat_id, target.id)
        .await
        .is_ok_and(|m| m.is_creator)
    {
        let crown = tag(emoji::CROWN);
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!("<h4>{crown} مالک گروه</h4><p>مالک گروه بالاترین سطح دسترسی را دارد.</p>"),
            None,
        )
        .await;
        return;
    }
    let mut admins = group_data.player_admins;
    if !admins.contains(&target.id) {
        admins.push(target.id);
        let _ = state
            .db
            .update_group_roles(chat_id, Some(&admins), None)
            .await;
    }
    let t_mention = user_display_mention(&target);
    let s_mention = html_mention(user_id, "کاربر");
    let star = tag(emoji::STAR);
    let html = format!(
        "<h4>{star} ارتقا به مدیر پلیر</h4>\
         <table bordered compact>\
           <tr><th>کاربر</th><td>{t_mention}</td></tr>\
           <tr><th>توسط</th><td>{s_mention}</td></tr>\
         </table>"
    );
    safe_reply_rich(state, chat_id, reply, html, None).await;
}

async fn handle_demote_player(state: &AppState, msg: &IncomingMessage, chat_id: i64, user_id: i64) {
    let reply = ReplyTarget::from_msg(msg);
    let Ok(Some(group_data)) = state.db.get_group(chat_id).await else {
        return;
    };
    let is_bot_admin = owner::is_sudo(state, user_id).await;
    let is_sender_vice = group_data.player_vices.contains(&user_id);
    let is_sender_owner = inspect_channel_member(&state.bot, chat_id, user_id)
        .await
        .is_ok_and(|m| m.is_creator);
    if !(is_sender_owner || is_sender_vice || is_bot_admin) {
        return;
    }
    let Some(target) = extract_target_user(state, msg, chat_id, &DEMOTE_PLAYER_RE).await else {
        let user_ic = tag(emoji::USER);
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!("<h4>{user_ic} کاربر مشخص نشد</h4><p>لطفاً روی پیام کاربر مورد نظر <b>ریپلای</b> بزنید یا یوزرنیم / آیدی عددی او را بعد از دستور بنویسید.</p>"),
            None,
        )
        .await;
        return;
    };
    let bot_id = state.bot_user().await.map(|u| u.id).unwrap_or(0);
    if target.id == bot_id {
        let ban = tag(emoji::BAN);
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!("<h4>{ban} عملیات نامعتبر</h4><p>نمی توانید ربات را عزل کنید.</p>"),
            None,
        )
        .await;
        return;
    }
    if owner::is_sudo(state, target.id).await {
        let lock = tag(emoji::LOCK);
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!("<h4>{lock} مقام دار ربات</h4><p>این کاربر از مقام داران ربات است و امکان عزل او وجود ندارد.</p>"),
            None,
        )
        .await;
        return;
    }
    if inspect_channel_member(&state.bot, chat_id, target.id)
        .await
        .is_ok_and(|m| m.is_creator)
    {
        let crown = tag(emoji::CROWN);
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!("<h4>{crown} مالک گروه</h4><p>امکان عزل مالک گروه وجود ندارد.</p>"),
            None,
        )
        .await;
        return;
    }
    if is_sender_vice
        && !is_sender_owner
        && !is_bot_admin
        && group_data.player_vices.contains(&target.id)
    {
        let ban = tag(emoji::BAN);
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!("<h4>{ban} عدم دسترسی</h4><p>شما نمی توانید یک معاون دیگر را عزل کنید.</p>"),
            None,
        )
        .await;
        return;
    }
    let mut admins = group_data.player_admins;
    if admins.contains(&target.id) {
        admins.retain(|&id| id != target.id);
        let _ = state
            .db
            .update_group_roles(chat_id, Some(&admins), None)
            .await;
        let t_mention = user_display_mention(&target);
        let s_mention = html_mention(user_id, "کاربر");
        let down = tag(emoji::DOWN);
        let html = format!(
            "<h4>{down} عزل مدیر پلیر</h4>\
             <table bordered compact>\
               <tr><th>کاربر</th><td>{t_mention}</td></tr>\
               <tr><th>توسط</th><td>{s_mention}</td></tr>\
             </table>"
        );
        safe_reply_rich(state, chat_id, reply, html, None).await;
    } else {
        let info = tag(emoji::INFO);
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!("<h4>{info} نتیجه بررسی</h4><p>این کاربر در لیست مدیران پلیر نیست.</p>"),
            None,
        )
        .await;
    }
}

async fn handle_list_player_admins(
    state: &AppState,
    msg: &IncomingMessage,
    chat_id: i64,
    user_id: i64,
) {
    let reply = ReplyTarget::from_msg(msg);
    let Ok(Some(group_data)) = state.db.get_group(chat_id).await else {
        return;
    };
    let has_access = group_data.player_admins.contains(&user_id)
        || is_group_creator_or_sudo(state, chat_id, user_id).await;
    if !has_access {
        return;
    }
    let mut owner_id = 0;
    if let Ok(admins) = state.bot.get_chat_administrators(chat_id).await {
        for m in admins {
            if m.status == ParticipantStatus::Creator {
                owner_id = m.user.id;
                break;
            }
        }
    }
    let real_ids: Vec<i64> = group_data
        .player_admins
        .into_iter()
        .filter(|uid| !group_data.player_vices.contains(uid) && *uid != owner_id)
        .collect();
    if real_ids.is_empty() {
        let clip = tag(emoji::CLIP);
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!("<h4>{clip} مدیران پلیر</h4><p>لیست مدیران پلیر خالی است.</p>"),
            None,
        )
        .await;
        return;
    }
    let mut rows_html = String::new();
    for (idx, uid) in real_ids.iter().enumerate() {
        let label = match fetch_single_user(&state.bot, (*uid).into()).await {
            Some(u) => user_display_mention(&u),
            None => format!("کاربر (<code>{uid}</code>)"),
        };
        rows_html.push_str(&format!(
            "<tr><td>{}</td><td>{label}</td><td><code>{uid}</code></td></tr>",
            idx + 1
        ));
    }
    let clip = tag(emoji::CLIP);
    let html = format!(
        "<h4>{clip} لیست مدیران پلیر</h4>\
         <table bordered striped compact>\
           <tr><th>#</th><th>نام</th><th>آیدی</th></tr>\
           {rows_html}\
         </table>"
    );
    safe_reply_rich(state, chat_id, reply, html, None).await;
}

async fn handle_clear_player_admins(
    state: &AppState,
    msg: &IncomingMessage,
    chat_id: i64,
    user_id: i64,
) {
    let reply = ReplyTarget::from_msg(msg);
    let Ok(Some(group_data)) = state.db.get_group(chat_id).await else {
        return;
    };
    if !is_group_creator_or_sudo(state, chat_id, user_id).await {
        return;
    }
    let mut to_keep: HashSet<i64> = group_data.player_vices.into_iter().collect();
    if let Ok(admins) = state.bot.get_chat_administrators(chat_id).await {
        for m in admins {
            if m.status == ParticipantStatus::Creator {
                to_keep.insert(m.user.id);
                break;
            }
        }
    }
    let removed = group_data
        .player_admins
        .iter()
        .filter(|uid| !to_keep.contains(uid))
        .count();
    if removed == 0 {
        let clip = tag(emoji::CLIP);
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!("<h4>{clip} پاک سازی مدیران</h4><p>لیست مدیران پلیر از قبل خالی است.</p>"),
            None,
        )
        .await;
        return;
    }
    let keep_vec: Vec<i64> = to_keep.into_iter().collect();
    let _ = state
        .db
        .update_group_roles(chat_id, Some(&keep_vec), None)
        .await;
    let s_mention = html_mention(user_id, "کاربر");
    let trash = tag(emoji::TRASH);
    safe_reply_rich(
        state,
        chat_id,
        reply,
        format!("<h4>{trash} پاک سازی مدیران</h4><p>لیست مدیران پلیر توسط {s_mention} پاک سازی شد.</p>"),
        None,
    )
    .await;
}

async fn handle_setup_cover(state: &Arc<AppState>, msg: &IncomingMessage, chat_id: i64) {
    let reply = ReplyTarget::from_msg(msg);
    let Some(rid) = msg.reply_to_message_id() else {
        let warn = tag(emoji::WARN);
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!("<h4>{warn} فایل یافت نشد</h4><p>لطفاً جهت پخش روی یک فایل صوتی یا تصویری ریپلای کنید.</p>"),
            None,
        )
        .await;
        return;
    };
    let Ok(msgs) = state.bot.get_messages(chat_id, &[rid]).await else {
        let warn = tag(emoji::WARN);
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!("<h4>{warn} پیام در دسترس نیست</h4><p>امکان دریافت پیام ریپلای شده وجود نداشت؛ لطفاً دوباره امتحان کنید.</p>"),
            None,
        )
        .await;
        return;
    };
    let Some(replied) = msgs.into_iter().next() else {
        let warn = tag(emoji::WARN);
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!("<h4>{warn} پیام یافت نشد</h4><p>پیام ریپلای شده حذف شده یا در دسترس نیست.</p>"),
            None,
        )
        .await;
        return;
    };
    let Some(raw_media) = replied.media() else {
        let warn = tag(emoji::WARN);
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!("<h4>{warn} نوع رسانه نامعتبر</h4><p>لطفاً روی یک عکس یا گیف ریپلای کنید.</p>"),
            None,
        )
        .await;
        return;
    };
    let photo = replied.photo();
    let doc = replied.document();
    let is_anim = doc.as_ref().is_some_and(|d| {
        d.is_animated() || d.mime_type() == "video/mp4" || d.mime_type() == "image/gif"
    });
    if photo.is_none() && !is_anim {
        let warn = tag(emoji::WARN);
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!("<h4>{warn} نوع رسانه نامعتبر</h4><p>لطفاً روی یک عکس یا گیف ریپلای کنید.</p>"),
            None,
        )
        .await;
        return;
    }
    let size = ferogram::media::size_from_media(raw_media).unwrap_or(0);
    if size > 8 * 1024 * 1024 {
        let warn = tag(emoji::WARN);
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!("<h4>{warn} حجم بیش از حد مجاز</h4><p>حجم ویدیو یا عکس کاور باید کمتر از <b>۸ مگابایت</b> باشد.</p>"),
            None,
        )
        .await;
        return;
    }

    let media_type = if is_anim { "animation" } else { "photo" };
    let ext = if is_anim {
        if doc.as_ref().is_some_and(|d| d.mime_type() == "image/gif") {
            "gif"
        } else {
            "mp4"
        }
    } else {
        "jpg"
    };
    let cache_id = uuid::Uuid::new_v4().to_string()[..8].to_string();
    let _ = tokio::fs::create_dir_all(&state.config.assets_dir).await;
    let pending_path = state
        .config
        .assets_dir
        .join(format!("cover_{cache_id}.{ext}"));
    if let Err(e) = state
        .bot
        .download_media(raw_media, MediaQuality::Highest, &pending_path, None)
        .await
    {
        safe_reply_rich(
            state,
            chat_id,
            reply,
            friendly_error(&e.to_string(), "ذخیره کاور"),
            None,
        )
        .await;
        return;
    }

    let existing = state.db.get_global_cover().await.ok().flatten();
    if existing.is_some() {
        state.setup_cache.write().await.insert(
            cache_id.clone(),
            SetupCoverEntry {
                media_type: media_type.to_string(),
                local_path: pending_path,
            },
        );
        let rows = vec![vec![
            Btn::cb_icon(emoji::CHECK, "بله، جایگزین شود", format!("cnf_set_{cache_id}")),
            Btn::cb_icon(emoji::CLOSE, "خیر، انصراف", "cancel_set"),
        ]];
        let photo_ic = tag(emoji::PHOTO);
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!("<h4>{photo_ic} تایید تغییر کاور</h4><p>شما قبلاً یک رسانه برای کاور پیش فرض تنظیم کرده اید. آیا جایگزین شود؟</p>"),
            Some(&rows),
        )
        .await;
    } else {
        let final_path = state.config.assets_dir.join(format!("global_cover.{ext}"));
        let _ = tokio::fs::rename(&pending_path, &final_path).await;
        let lp = final_path.to_string_lossy().to_string();
        let _ = state.db.set_global_cover(media_type, None, Some(&lp)).await;
        let check = tag(emoji::CHECK);
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!("<h4>{check} کاور تنظیم شد</h4><p>رسانه جدید با موفقیت به عنوان کاور پیش فرض ذخیره شد.</p>"),
            None,
        )
        .await;
    }
}

async fn handle_play_media(
    state: &Arc<AppState>,
    msg: &IncomingMessage,
    chat_id: i64,
    user_id: i64,
) {
    let reply = ReplyTarget::from_msg(msg);
    if !state.db.is_group_installed(chat_id).await {
        let close = tag(emoji::CLOSE);
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!("<h4>{close} ربات نصب نشده است</h4><p>لطفاً ابتدا مالک گروه دستور <code>نصب</code> را ارسال کند.</p>"),
            None,
        )
        .await;
        return;
    }
    if !has_group_player_permission(state, chat_id, user_id, false).await {
        return;
    }
    if !check_join_status(state, Some(chat_id), user_id, reply, true, true).await {
        return;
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
        return;
    }

    let Some(rid) = msg.reply_to_message_id() else {
        let warn = tag(emoji::WARN);
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!("<h4>{warn} فایل یافت نشد</h4><p>لطفاً جهت پخش روی یک فایل صوتی یا تصویری ریپلای کنید.</p>"),
            None,
        )
        .await;
        return;
    };
    let Ok(msgs) = state.bot.get_messages(chat_id, &[rid]).await else {
        let warn = tag(emoji::WARN);
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!("<h4>{warn} پیام در دسترس نیست</h4><p>امکان دریافت پیام ریپلای شده وجود نداشت؛ لطفاً دوباره امتحان کنید.</p>"),
            None,
        )
        .await;
        return;
    };
    let Some(replied) = msgs.into_iter().next() else {
        let warn = tag(emoji::WARN);
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!("<h4>{warn} پیام یافت نشد</h4><p>پیام ریپلای شده حذف شده یا در دسترس نیست.</p>"),
            None,
        )
        .await;
        return;
    };
    let Some(raw_media) = replied.media() else {
        let warn = tag(emoji::WARN);
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!("<h4>{warn} فایل یافت نشد</h4><p>لطفاً جهت پخش روی یک فایل صوتی یا تصویری ریپلای کنید.</p>"),
            None,
        )
        .await;
        return;
    };
    let Some(doc) = replied.document() else {
        let warn = tag(emoji::WARN);
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!("<h4>{warn} نوع فایل نامعتبر</h4><p>لطفاً جهت پخش روی یک فایل صوتی یا تصویری ریپلای کنید.</p>"),
            None,
        )
        .await;
        return;
    };
    let mime = doc.mime_type().to_string();
    let mut is_audio = false;
    let mut is_video = mime.starts_with("video/");
    let mut doc_title = None;
    let mut doc_duration: i64 = 0;

    for attr in &doc.raw.attributes {
        match attr {
            tl::enums::DocumentAttribute::Audio(a) => {
                is_audio = true;
                doc_duration = i64::from(a.duration);
                if let Some(t) = &a.title
                    && !t.is_empty()
                {
                    doc_title = Some(t.clone());
                }
            }
            tl::enums::DocumentAttribute::Video(v) => {
                is_video = true;
                if doc_duration == 0 {
                    doc_duration = v.duration as i64;
                }
            }
            _ => {}
        }
    }
    if !(is_audio || is_video || mime.starts_with("audio/")) {
        let warn = tag(emoji::WARN);
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!("<h4>{warn} فایل غیرمجاز</h4><p>لطفاً فقط روی فایل های صوتی یا ویدیویی ریپلای کنید.</p>"),
            None,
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
            let vol = tag(emoji::VOL_UP);
            safe_reply_rich(
                state,
                chat_id,
                reply,
                format!("<h4>{vol} پخش فعال</h4><p>رسانه دیگری هم اکنون در حال پخش است و لیست انتظار غیرفعال می باشد.</p>"),
                None,
            )
            .await;
            return;
        }
    }

    let timer = tag(emoji::TIMER);
    let Some(status_id) = safe_reply_rich(
        state,
        chat_id,
        reply,
        format!("<h4>{timer} آماده سازی پخش</h4><p>« ۱/۳ » بررسی و تایید فایل…</p>"),
        None,
    )
    .await
    else {
        return;
    };
    tokio::time::sleep(Duration::from_secs(1)).await;
    let down_ic = tag(emoji::DOWN);
    safe_edit_rich(
        state,
        chat_id,
        status_id,
        format!("<h4>{down_ic} آماده سازی پخش</h4><p>« ۲/۳ » دریافت محتوا از سرور…</p>"),
        None,
        true,
    )
    .await;

    let _ = tokio::fs::create_dir_all(&state.config.downloads_dir).await;
    let orig_name = doc.file_name().unwrap_or("media.bin");
    let ext = Path::new(orig_name)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or(if is_video { "mp4" } else { "mp3" });
    let dest_path: PathBuf = state.config.downloads_dir.join(format!(
        "tg_{}_{}_{}.{}",
        chat_id.abs(),
        rid,
        &uuid::Uuid::new_v4().to_string()[..6],
        ext
    ));

    if let Err(e) = state
        .bot
        .download_media(raw_media, MediaQuality::Highest, &dest_path, None)
        .await
    {
        let _ = tokio::fs::remove_file(&dest_path).await;
        delete_chat_messages(&state.bot, chat_id, &[status_id]).await;
        let err_out = friendly_error(&e.to_string(), "آماده سازی پخش");
        safe_reply_rich(state, chat_id, reply, err_out, None).await;
        return;
    }

    let file_size = tokio::fs::metadata(&dest_path)
        .await
        .ok()
        .map(|m| m.len())
        .or_else(|| u64::try_from(doc.size()).ok());
    let file_size_str = get_readable_file_size(file_size);

    let music = tag(emoji::MUSIC);
    safe_edit_rich(
        state,
        chat_id,
        status_id,
        format!("<h4>{music} آماده سازی پخش</h4><p>« ۳/۳ » آماده سازی جهت پخش…</p>"),
        None,
        true,
    )
    .await;

    let title = doc_title
        .or_else(|| doc.file_name().map(str::to_string))
        .unwrap_or_else(|| String::from("فایل مدیا"));
    let duration = if doc_duration > 0 {
        doc_duration
    } else {
        media::get_media_duration(&dest_path).await as i64
    };
    let file_path_str = dest_path.to_string_lossy().to_string();
    let requester_mention = match msg.sender_user().await.ok().flatten() {
        Some(u) => html_mention(u.id(), u.first_name().unwrap_or("کاربر")),
        None => html_mention(user_id, "کاربر"),
    };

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
            let _ = tokio::fs::remove_file(&dest_path).await;
            let vol = tag(emoji::VOL_UP);
            safe_edit_rich(
                state,
                chat_id,
                status_id,
                format!("<h4>{vol} پخش فعال</h4><p>رسانه دیگری در حال پخش است.</p>"),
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
            has_video: is_video,
            track_type: String::from("File"),
            requester_id: Some(user_id),
            requester_name: Some(requester_mention),
            size_str: Some(file_size_str),
            download_url: None,
            file_id: None,
            cinema_meta: None,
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
        let titles: Vec<String> = current_queue
            .iter()
            .map(|q| {
                if q.title.is_empty() {
                    String::from("فایل مدیا")
                } else {
                    q.title.clone()
                }
            })
            .collect();
        let queued_html = texts::queue_list_html(&titles);
        if safe_edit_rich(state, chat_id, status_id, &queued_html, None, true)
            .await
            .is_none()
        {
            safe_reply_rich(state, chat_id, reply, queued_html, None).await;
        }
        controls::update_interface(state, chat_id, true).await;
        return;
    }

    let (effective_video, video_permit, profile) =
        acquire_or_reuse_video_permit(state, None, is_video);

    if let Err(e) = play_with_retry_at_profile(
        state,
        chat_id,
        &file_path_str,
        Duration::ZERO,
        true,
        Some(profile),
    )
    .await
    {
        drop(video_permit);
        drop(_guard);
        let _ = tokio::fs::remove_file(&dest_path).await;
        delete_chat_messages(&state.bot, chat_id, &[status_id]).await;
        if e.contains("No audio source found") {
            let close = tag(emoji::CLOSE);
            safe_reply_rich(
                state,
                chat_id,
                reply,
                format!("<h4>{close} خطای فایل</h4><p>متأسفانه این فایل خراب است یا منبع صوتی ندارد.</p>"),
                None,
            )
            .await;
            return;
        }
        if e.contains("NoActiveGroupCall") || e.contains("GROUPCALL_INVALID") {
            let inbox = tag(emoji::INBOX);
            safe_reply_rich(
                state,
                chat_id,
                reply,
                format!("<h4>{inbox} ویس چت غیرفعال</h4><p>تماس صوتی گروه باز نیست؛ لطفاً ابتدا ویس چت را باز کنید.</p>"),
                None,
            )
            .await;
            return;
        }
        let msg_text = friendly_error(&e, "پخش رسانه");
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
            let rows = add_helper_rows();
            safe_reply_rich(state, chat_id, reply, msg_text, Some(&rows)).await;
            return;
        }
        safe_reply_rich(state, chat_id, reply, msg_text, None).await;
        return;
    }

    let active_hid = state
        .resolve_helper_for_chat(chat_id)
        .await
        .map(|h| h.user_id)
        .unwrap_or(0);
    let run_id = next_run_id();
    let title_for_panel = title.clone();
    let heading = String::from("در حال پخش در ویس چت");
    let pb = PlaybackState {
        path: file_path_str,
        title,
        duration,
        size_str: file_size_str,
        started_at: Instant::now(),
        start_unix: now_unix_f64(),
        offset: 0,
        panel_msg_id: None,
        panel_collapsed: false,
        panel_heading: heading.clone(),
        panel_source_label: String::from("پلتفرم"),
        panel_source_value: String::from("از طریق تلگرام"),
        panel_requester_html: requester_mention.clone(),
        helper_id: active_hid,
        is_muted: false,
        is_paused: false,
        volume: 100,
        speed: 1.0,
        is_looping: false,
        requester_id: Some(user_id),
        run_id,
        has_video: effective_video,
        download_url: None,
        telegram_source: Some(TelegramFileSource {
            chat_id,
            message_id: rid,
        }),
        legacy_file_id: None,
        platform_label: String::from("از طریق تلگرام"),
        suppress_end_until: now_unix_f64() + 2.0,
        cinema_meta: None,
        video_permit,
    };
    state.current_playing.write().await.insert(chat_id, pb);
    drop(_guard);
    delete_chat_messages(&state.bot, chat_id, &[status_id]).await;

    let rows = player_rows(chat_id, duration, 0, false, 100, false, false, 0, false);
    if let Some(pid) = send_player_panel(
        state,
        chat_id,
        reply,
        "در حال پخش در ویس چت",
        &title_for_panel,
        "پلتفرم",
        "از طریق تلگرام",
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
    spawn_panel_progress_updater(state.clone(), chat_id, run_id);
}

async fn handle_add_helper_cb(state: &Arc<AppState>, query: &CallbackQuery) {
    let Some(chat_id) = query.chat_peer.as_ref().map(peer_to_bot_id) else {
        return;
    };
    let Some(msg_id) = query.message_id else {
        return;
    };
    let uid = query.user_id;
    let mut allowed = owner::is_sudo(state, uid).await;
    if !allowed && let Ok(Some(g)) = state.db.get_group(chat_id).await {
        allowed = g.player_admins.contains(&uid) || g.player_vices.contains(&uid);
    }
    if !allowed {
        allowed = inspect_channel_member(&state.bot, chat_id, uid)
            .await
            .is_ok_and(|m| m.is_creator || m.is_admin);
    }
    if !allowed {
        answer_callback(state, query, Some("شما دسترسی ندارید"), true).await;
        return;
    }

    let bot_id = state.bot_user().await.map(|u| u.id).unwrap_or(0);
    let me = inspect_channel_member(&state.bot, chat_id, bot_id)
        .await
        .unwrap_or_default();
    if !(me.is_admin && me.can_promote_members && me.can_invite_users) {
        let mut owner_mention = String::from("مالک محترم");
        if let Ok(admins) = state.bot.get_chat_administrators(chat_id).await {
            for m in admins {
                if m.status == ParticipantStatus::Creator {
                    owner_mention = user_display_mention(&m.user);
                    break;
                }
            }
        }
        let lock = tag(emoji::LOCK);
        let final_html = format!(
            "<h4>{lock} نیاز به دسترسی کامل</h4>\
             <p>مالک محترم {owner_mention}، لطفاً ربات را <b>فول ادمین</b> کنید تا بتوانم ربات هلپر را به گروه اضافه و ارتقا دهم.</p>"
        );
        safe_edit_rich(
            state,
            chat_id,
            msg_id,
            final_html,
            Some(&add_helper_rows()),
            true,
        )
        .await;
        answer_callback(state, query, Some("❌ هنوز ربات فول ادمین نشده است."), true).await;
        return;
    }

    let helper_user = match resolve_helper_user(state).await {
        Ok(u) => u,
        Err(e) => {
            let err = friendly_error(&e.to_string(), "افزودن هلپر");
            answer_callback(state, query, Some(&alert_text(&err)), true).await;
            return;
        }
    };
    if let Ok(hm) = inspect_channel_member(&state.bot, chat_id, helper_user.id).await
        && hm.is_banned
    {
        let (unbanned, err) = unban_helper_if_banned(&state.bot, chat_id, helper_user.id).await;
        if !unbanned {
            let msg = err.unwrap_or_default();
            answer_callback(state, query, Some(&alert_text(&msg)), true).await;
            return;
        }
    }

    let (joined, join_err) = join_assistant_to_chat(state, chat_id, &helper_user).await;
    if !joined {
        let err = join_err.unwrap_or_default();
        answer_callback(state, query, Some(&alert_text(&err)), true).await;
        return;
    }

    match promote_helper_member(&state.bot, chat_id, helper_user.id, true).await {
        Ok(()) => {
            answer_callback(state, query, Some("هلپر با موفقیت اضافه و ادمین شد."), true).await;
            delete_chat_messages(&state.bot, chat_id, &[msg_id]).await;
        }
        Err(e) => {
            let err_s = e.to_string();
            if err_s.contains("RIGHT_FORBIDDEN")
                || err_s.to_lowercase().contains("not enough rights")
            {
                answer_callback(state, query, Some("❌ هنوز ربات فول ادمین نشده است."), true).await;
            } else {
                let err = friendly_error(&err_s, "ارتقای هلپر");
                answer_callback(state, query, Some(&alert_text(&err)), true).await;
            }
        }
    }
}

async fn handle_player_cb(
    state: &Arc<AppState>,
    query: &CallbackQuery,
    action: &str,
    chat_id: i64,
) {
    let uid = query.user_id;
    let msg_id = query.message_id.unwrap_or(0);

    let allowed = has_group_player_permission(state, chat_id, uid, true).await;
    if !allowed {
        answer_callback(
            state,
            query,
            Some("⛔ شما دسترسی ندارید! فقط درخواست کننده یا مدیران مجاز هستند."),
            true,
        )
        .await;
        return;
    }

    tracing::info!(
        "Player panel callback chat={} uid={} msg_id={} action={}",
        chat_id,
        uid,
        msg_id,
        action
    );

    let result: Result<(), String> = async {
        match action {
            "replay" => handle_replay_cb(state, query, chat_id, msg_id).await,
            "stop" => {
                let outcome = crate::telegram_helpers::stop_chat_playback(state, chat_id).await;
                if let Some(ref err) = outcome.leave_error {
                    tracing::warn!("Player stop leave failed in {chat_id}: {err}");
                }

                answer_callback(state, query, Some("⏹ پخش متوقف شد"), false).await;
                let mut to_delete = Vec::new();
                if msg_id != 0 {
                    to_delete.push(msg_id);
                }
                if let Some(ref d) = outcome.stopped
                    && let Some(pid) = d.panel_msg_id
                    && pid != 0
                    && pid != msg_id
                {
                    to_delete.push(pid);
                }
                if !to_delete.is_empty() {
                    delete_chat_messages(&state.bot, chat_id, &to_delete).await;
                }
                let stopper = match fetch_single_user(&state.bot, uid.into()).await {
                    Some(u) => user_display_mention(&u),
                    None => html_mention(uid, "کاربر"),
                };
                let stop = tag(emoji::STOP);
                safe_send_rich(
                    state,
                    chat_id,
                    format!(
                        "<h4>{stop} توقف پخش</h4><p>پخش توسط {stopper} متوقف شد و صف پاک سازی گردید.</p>"
                    ),
                    None,
                )
                .await;
                Ok(())
            }
            "skip" => handle_skip_cb(state, query, chat_id, msg_id).await,
            "vup" | "vdown" => {
                let lock = state.chat_lock(chat_id).await;
                let _guard = lock.lock().await;
                let Some(d) = state.current_playing.read().await.get(&chat_id).cloned() else {
                    drop(_guard);
                    answer_callback(state, query, Some("پخش فعالی یافت نشد"), true).await;
                    return Ok(());
                };
                let new_vol = if action == "vup" {
                    (d.volume + 10).min(200)
                } else {
                    if d.volume - 10 < 10 {
                        drop(_guard);
                        answer_callback(state, query, Some("❌ کمتر از ۱۰ مجاز نیست!"), true).await;
                        return Ok(());
                    }
                    (d.volume - 10).max(0)
                };
                let calls = state.calls_for_chat(chat_id).await;
                if d.is_muted {
                    let _ = calls.unmute(chat_id).await;
                }
                let helper_id = if d.helper_id != 0 {
                    d.helper_id
                } else {
                    state
                        .resolve_helper_for_chat(chat_id)
                        .await
                        .map(|h| h.user_id)
                        .unwrap_or(0)
                };
                if let Err(e) = calls.set_volume(chat_id, helper_id, new_vol * 100).await {
                    let msg = e.to_string();
                    if matches!(
                        e,
                        tgcalls::TgCallsError::NotJoined
                            | tgcalls::TgCallsError::NoActiveGroupCall
                            | tgcalls::TgCallsError::WorkerGone
                    ) {
                        return Err(msg);
                    }
                    tracing::warn!(
                        "calls.set_volume non-fatal error in {chat_id} (helper={helper_id}, vol={new_vol}%): {msg}"
                    );
                }
                {
                    let mut map = state.current_playing.write().await;
                    if let Some(entry) = map.get_mut(&chat_id) {
                        entry.is_muted = false;
                        entry.volume = new_vol;
                    }
                }
                drop(_guard);
                answer_callback(state, query, Some(&format!("🔊 ولوم: {new_vol}%")), false).await;
                update_cb_markup(state, chat_id, msg_id).await;
                Ok(())
            }
            "mute" => {
                let lock = state.chat_lock(chat_id).await;
                let _guard = lock.lock().await;
                if !state.current_playing.read().await.contains_key(&chat_id) {
                    drop(_guard);
                    answer_callback(state, query, Some("پخش فعالی یافت نشد"), true).await;
                    return Ok(());
                }
                let calls = state.calls_for_chat(chat_id).await;
                calls.mute(chat_id).await.map_err(|e| e.to_string())?;
                if let Some(entry) = state.current_playing.write().await.get_mut(&chat_id) {
                    entry.is_muted = true;
                }
                drop(_guard);
                answer_callback(state, query, Some("🔇 بیصدا شد"), false).await;
                update_cb_markup(state, chat_id, msg_id).await;
                Ok(())
            }
            "unmute" => {
                let lock = state.chat_lock(chat_id).await;
                let _guard = lock.lock().await;
                if !state.current_playing.read().await.contains_key(&chat_id) {
                    drop(_guard);
                    answer_callback(state, query, Some("پخش فعالی یافت نشد"), true).await;
                    return Ok(());
                }
                let calls = state.calls_for_chat(chat_id).await;
                calls.unmute(chat_id).await.map_err(|e| e.to_string())?;
                if let Some(entry) = state.current_playing.write().await.get_mut(&chat_id) {
                    entry.is_muted = false;
                }
                drop(_guard);
                answer_callback(state, query, Some("🔊 باصدا شد"), false).await;
                update_cb_markup(state, chat_id, msg_id).await;
                Ok(())
            }
            "pause" => {
                let lock = state.chat_lock(chat_id).await;
                let _guard = lock.lock().await;
                let already = state
                    .current_playing
                    .read()
                    .await
                    .get(&chat_id)
                    .map(|d| d.is_paused);
                match already {
                    None => {
                        drop(_guard);
                        answer_callback(state, query, Some("پخش فعالی یافت نشد"), true).await;
                    }
                    Some(true) => {
                        drop(_guard);
                        answer_callback(state, query, Some("⏸ پخش از قبل متوقف است."), false).await;
                    }
                    Some(false) => {
                        let calls = state.calls_for_chat(chat_id).await;
                        calls.pause(chat_id).await.map_err(|e| e.to_string())?;
                        {
                            let mut map = state.current_playing.write().await;
                            if let Some(d) = map.get_mut(&chat_id) {
                                d.offset += (d.started_at.elapsed().as_secs_f64() * d.speed) as i64;
                                if d.duration > 0 {
                                    d.offset = d.offset.min(d.duration);
                                }
                                d.is_paused = true;
                            }
                        }
                        drop(_guard);
                        answer_callback(state, query, Some("⏸ مکث"), false).await;
                        update_cb_markup(state, chat_id, msg_id).await;
                    }
                }
                Ok(())
            }
            "resume" => {
                let lock = state.chat_lock(chat_id).await;
                let _guard = lock.lock().await;
                let paused = state
                    .current_playing
                    .read()
                    .await
                    .get(&chat_id)
                    .map(|d| d.is_paused);
                match paused {
                    None => {
                        drop(_guard);
                        answer_callback(state, query, Some("پخش فعالی یافت نشد"), true).await;
                    }
                    Some(false) => {
                        drop(_guard);
                        answer_callback(state, query, Some("▶️ پخش در حال اجراست."), false).await;
                    }
                    Some(true) => {
                        let calls = state.calls_for_chat(chat_id).await;
                        calls.resume(chat_id).await.map_err(|e| e.to_string())?;
                        {
                            let mut map = state.current_playing.write().await;
                            if let Some(d) = map.get_mut(&chat_id) {
                                d.is_paused = false;
                                d.started_at = Instant::now();
                            }
                        }
                        drop(_guard);
                        answer_callback(state, query, Some("▶️ ادامه"), false).await;
                        update_cb_markup(state, chat_id, msg_id).await;
                    }
                }
                Ok(())
            }
            "looptoggle" => {
                let lock = state.chat_lock(chat_id).await;
                let _guard = lock.lock().await;
                if !state.current_playing.read().await.contains_key(&chat_id) {
                    drop(_guard);
                    answer_callback(state, query, Some("پخش فعالی یافت نشد"), true).await;
                    return Ok(());
                }
                let queue_len = state
                    .db
                    .get_group(chat_id)
                    .await
                    .ok()
                    .flatten()
                    .map(|g| g.queue.len())
                    .unwrap_or(0);
                if queue_len > 0 {
                    drop(_guard);
                    answer_callback(
                        state,
                        query,
                        Some("⚠️ به دلیل وجود رسانه در صف، تکرار غیرفعال است."),
                        true,
                    )
                    .await;
                    return Ok(());
                }
                let new_loop = {
                    let mut map = state.current_playing.write().await;
                    let Some(d) = map.get_mut(&chat_id) else {
                        return Ok(());
                    };
                    d.is_looping = !d.is_looping;
                    d.is_looping
                };
                drop(_guard);
                let alert = if new_loop {
                    "🔄 تکرار فعال شد"
                } else {
                    "❌ تکرار غیرفعال شد"
                };
                answer_callback(state, query, Some(alert), false).await;
                update_cb_markup(state, chat_id, msg_id).await;
                Ok(())
            }
            "close" => {
                controls::collapse_player_panel(state, query, chat_id, msg_id, uid).await;
                Ok(())
            }
            "rw10" | "fw10" | "rw30" | "fw30" | "rw60" | "fw60" | "rw300" | "fw300" => {
                let lock = state.chat_lock(chat_id).await;
                let Ok(_guard) = lock.try_lock() else {
                    answer_callback(
                        state,
                        query,
                        Some("⏳ عملیات قبلی در حال انجام است؛ لحظه‌ای صبر کنید."),
                        false,
                    )
                    .await;
                    return Ok(());
                };
                let Some(d) = state.current_playing.read().await.get(&chat_id).cloned() else {
                    drop(_guard);
                    answer_callback(state, query, Some("پخش فعالی یافت نشد"), true).await;
                    return Ok(());
                };
                let cur_offset = if d.is_paused {
                    d.offset
                } else {
                    d.offset + (d.started_at.elapsed().as_secs_f64() * d.speed) as i64
                };
                let secs: i64 = action[2..].parse().unwrap_or(10);
                let is_fwd = action.starts_with("fw");
                let mut new_offset = if is_fwd {
                    cur_offset + secs
                } else {
                    cur_offset - secs
                };
                if new_offset < 0 {
                    new_offset = 0;
                }
                if d.duration > 0 && new_offset > d.duration {
                    new_offset = (d.duration - 1).max(0);
                }
                let unit = if secs >= 60 && secs % 60 == 0 {
                    format!("{} دقیقه", secs / 60)
                } else {
                    format!("{secs} ثانیه")
                };
                let txt = if is_fwd {
                    format!("⏩ {unit} جلو")
                } else {
                    format!("⏪ {unit} عقب")
                };
                answer_callback(state, query, Some(&txt), false).await;
                {
                    let mut map = state.current_playing.write().await;
                    if let Some(entry) = map.get_mut(&chat_id) {
                        entry.suppress_end_until = now_unix_f64() + 2.0;
                    }
                }
                let calls = state.calls_for_chat(chat_id).await;
                let seek_profile = if d.has_video {
                    state.config.default_video_profile()
                } else {
                    tgcalls::VideoProfile::audio_only()
                };
                calls
                    .seek_with_profile(
                        chat_id,
                        &d.path,
                        std::time::Duration::from_secs(new_offset as u64),
                        seek_profile,
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                if d.is_muted {
                    let _ = calls.mute(chat_id).await;
                } else if d.volume != 100 {
                    let hid = if d.helper_id != 0 {
                        d.helper_id
                    } else {
                        state
                            .resolve_helper_for_chat(chat_id)
                            .await
                            .map(|h| h.user_id)
                            .unwrap_or(0)
                    };
                    if hid != 0 {
                        let _ = calls.set_volume(chat_id, hid, d.volume * 100).await;
                    }
                }
                {
                    let mut map = state.current_playing.write().await;
                    if let Some(entry) = map.get_mut(&chat_id) {
                        entry.started_at = Instant::now();
                        entry.offset = new_offset;
                        entry.speed = 1.0;
                        entry.is_paused = false;
                    }
                }
                drop(_guard);
                update_cb_markup(state, chat_id, msg_id).await;
                Ok(())
            }
            _ => Ok(()),
        }
    }
    .await;

    if let Err(e) = result {
        tracing::warn!("Player panel callback failed chat={chat_id} action={action}: {e}");
        let err_txt = friendly_error(&e, "کنترل پلیر");
        if !state.is_callback_answered(query.query_id).await {
            answer_callback(state, query, Some(&alert_text(&err_txt)), true).await;
        } else {
            safe_send_rich(state, chat_id, err_txt, None).await;
        }
    }
}

async fn update_cb_markup(state: &Arc<AppState>, chat_id: i64, msg_id: i32) {
    if msg_id == 0 {
        return;
    }
    let queue_len = state
        .db
        .get_group(chat_id)
        .await
        .ok()
        .flatten()
        .map(|g| g.queue.len())
        .unwrap_or(0);
    let Some(d) = state.current_playing.read().await.get(&chat_id).cloned() else {
        return;
    };
    if d.panel_collapsed {
        return;
    }
    let elapsed = if d.is_paused {
        d.offset
    } else {
        d.offset + (d.started_at.elapsed().as_secs_f64() * d.speed) as i64
    };
    let rows = player_rows(
        chat_id,
        d.duration,
        elapsed,
        d.is_muted,
        d.volume,
        d.is_paused,
        d.is_looping,
        queue_len,
        d.duration >= 3600,
    );
    safe_edit_markup(state, chat_id, msg_id, &rows, true).await;
}

async fn handle_replay_cb(
    state: &Arc<AppState>,
    query: &CallbackQuery,
    chat_id: i64,
    msg_id: i32,
) -> Result<(), String> {
    if state.current_playing.read().await.contains_key(&chat_id) {
        answer_callback(state, query, Some("رسانه دیگری در حال پخش می باشد."), true).await;
        return Ok(());
    }
    let Some(old_data) = state.replay_cache.read().await.get(&chat_id).cloned() else {
        answer_callback(state, query, Some("❌ اطلاعاتی یافت نشد."), true).await;
        return Ok(());
    };

    let mut file_path = old_data.path.clone();
    if file_path.is_empty() || !Path::new(&file_path).exists() {
        if let Some(ref d_url) = old_data.download_url {
            answer_callback(state, query, None, false).await;
            let timer = tag(emoji::TIMER);
            let dl_id = safe_send_rich(
                state,
                chat_id,
                format!("<h4>{timer} دانلود مجدد</h4><p>فایل از حافظه حذف شده است؛ در حال دریافت مجدد از سرور…</p>"),
                None,
            )
            .await;
            let base = state
                .config
                .downloads_dir
                .join(format!("replay_{chat_id}_{}", next_run_id()));
            let _ = tokio::fs::create_dir_all(&state.config.downloads_dir).await;
            match media::ytdlp_download(d_url, &base, old_data.has_video).await {
                Ok(dl) => {
                    file_path = dl.file_path.to_string_lossy().to_string();
                    if let Some(mid) = dl_id {
                        delete_chat_messages(&state.bot, chat_id, &[mid]).await;
                    }
                }
                Err(e) => {
                    if let Some(mid) = dl_id {
                        safe_edit_rich(
                            state,
                            chat_id,
                            mid,
                            friendly_error(&e.to_string(), "دانلود مجدد"),
                            None,
                            true,
                        )
                        .await;
                    }
                    return Ok(());
                }
            }
        } else if let Some(ref src) = old_data.telegram_source {
            answer_callback(state, query, None, false).await;
            let timer = tag(emoji::TIMER);
            let dl_id = safe_send_rich(
                state,
                chat_id,
                format!("<h4>{timer} دریافت مجدد</h4><p>در حال دریافت مجدد فایل از تلگرام…</p>"),
                None,
            )
            .await;
            let Ok(msgs) = state.bot.get_messages(src.chat_id, &[src.message_id]).await else {
                if let Some(mid) = dl_id {
                    let close = tag(emoji::CLOSE);
                    safe_edit_rich(
                        state,
                        chat_id,
                        mid,
                        format!("<h4>{close} خطای فایل</h4><p>فایل مبدا منقضی شده است.</p>"),
                        None,
                        true,
                    )
                    .await;
                }
                return Ok(());
            };
            let Some(m) = msgs.into_iter().next() else {
                if let Some(mid) = dl_id {
                    let close = tag(emoji::CLOSE);
                    safe_edit_rich(
                        state,
                        chat_id,
                        mid,
                        format!("<h4>{close} خطای فایل</h4><p>فایل مبدا یافت نشد.</p>"),
                        None,
                        true,
                    )
                    .await;
                }
                return Ok(());
            };
            let Some(raw_media) = m.media() else {
                return Ok(());
            };
            let dest = state
                .config
                .downloads_dir
                .join(format!("replay_tg_{chat_id}_{}.bin", next_run_id()));
            if let Err(e) = state
                .bot
                .download_media(raw_media, MediaQuality::Highest, &dest, None)
                .await
            {
                if let Some(mid) = dl_id {
                    safe_edit_rich(
                        state,
                        chat_id,
                        mid,
                        friendly_error(&e.to_string(), "دریافت مجدد فایل"),
                        None,
                        true,
                    )
                    .await;
                }
                return Ok(());
            }
            file_path = dest.to_string_lossy().to_string();
            if let Some(mid) = dl_id {
                delete_chat_messages(&state.bot, chat_id, &[mid]).await;
            }
        } else {
            answer_callback(
                state,
                query,
                Some("❌ فایل منقضی شده و لینک دانلود موجود نیست."),
                true,
            )
            .await;
            return Ok(());
        }
    } else {
        answer_callback(state, query, None, false).await;
    }

    let (ok, err_text, show_btn) = ensure_helper_ready(state, chat_id, true).await;
    if !ok {
        let rows = show_btn.then(add_helper_rows);
        safe_send_rich(
            state,
            chat_id,
            err_text.unwrap_or_default(),
            rows.as_deref(),
        )
        .await;
        return Ok(());
    }

    if msg_id != 0 {
        delete_chat_messages(&state.bot, chat_id, &[msg_id]).await;
    }
    let sparkles = tag(emoji::SPARKLES);
    let status_id = safe_send_rich(
        state,
        chat_id,
        format!("<h4>{sparkles} راه اندازی مجدد پخش…</h4><p>در حال برقراری ارتباط با ویس چت…</p>"),
        None,
    )
    .await;

    let lock = state.chat_lock(chat_id).await;
    let _guard = lock.lock().await;
    if state.current_playing.read().await.contains_key(&chat_id) {
        drop(_guard);
        if let Some(sid) = status_id {
            let warn = tag(emoji::WARN);
            safe_edit_rich(
                state,
                chat_id,
                sid,
                format!("<h4>{warn} امکان پخش مجدد نیست</h4><p>رسانه دیگری در حال پخش می باشد.</p>"),
                None,
                true,
            )
            .await;
        }
        return Ok(());
    }

    let (effective_video, replay_permit, replay_profile) =
        acquire_or_reuse_video_permit(state, None, old_data.has_video);
    if let Err(e) = play_with_retry_at_profile(
        state,
        chat_id,
        &file_path,
        Duration::ZERO,
        true,
        Some(replay_profile),
    )
    .await
    {
        drop(replay_permit);
        drop(_guard);
        if let Some(sid) = status_id {
            delete_chat_messages(&state.bot, chat_id, &[sid]).await;
        }
        safe_send_rich(state, chat_id, friendly_error(&e, "پخش مجدد"), None).await;
        return Ok(());
    }
    if let Some(sid) = status_id {
        delete_chat_messages(&state.bot, chat_id, &[sid]).await;
    }

    let run_id = next_run_id();
    let req_mention = match fetch_single_user(&state.bot, query.user_id.into()).await {
        Some(u) => user_display_mention(&u),
        None => html_mention(query.user_id, "کاربر"),
    };
    let title_for_panel = if old_data.title.is_empty() {
        String::from("فایل مدیا")
    } else {
        old_data.title.clone()
    };
    let active_hid = state
        .resolve_helper_for_chat(chat_id)
        .await
        .map(|h| h.user_id)
        .unwrap_or(0);
    let heading = String::from("پخش مجدد در ویس چت");
    let pb = PlaybackState {
        path: file_path,
        title: old_data.title,
        duration: old_data.duration,
        size_str: old_data.size_str,
        started_at: Instant::now(),
        start_unix: now_unix_f64(),
        offset: 0,
        panel_msg_id: None,
        panel_collapsed: false,
        panel_heading: heading.clone(),
        panel_source_label: String::from("نوع پخش"),
        panel_source_value: String::from("پخش مجدد"),
        panel_requester_html: req_mention.clone(),
        helper_id: active_hid,
        is_muted: false,
        is_paused: false,
        volume: 100,
        speed: 1.0,
        is_looping: false,
        requester_id: Some(query.user_id),
        run_id,
        has_video: effective_video,
        download_url: old_data.download_url,
        telegram_source: old_data.telegram_source,
        legacy_file_id: old_data.legacy_file_id,
        platform_label: old_data.platform_label,
        suppress_end_until: now_unix_f64() + 2.0,
        cinema_meta: old_data.cinema_meta,
        video_permit: replay_permit,
    };
    let duration = pb.duration;
    state.current_playing.write().await.insert(chat_id, pb);
    drop(_guard);

    let rows = player_rows(chat_id, duration, 0, false, 100, false, false, 0, false);
    if let Some(pid) = send_player_panel(
        state,
        chat_id,
        ReplyTarget::none(),
        "پخش مجدد در ویس چت",
        &title_for_panel,
        "نوع پخش",
        "پخش مجدد",
        &req_mention,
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
    spawn_panel_progress_updater(state.clone(), chat_id, run_id);
    Ok(())
}

async fn handle_skip_cb(
    state: &Arc<AppState>,
    query: &CallbackQuery,
    chat_id: i64,
    msg_id: i32,
) -> Result<(), String> {
    let lock = state.chat_lock(chat_id).await;
    let _guard = lock.lock().await;

    let mut queue_list = state
        .db
        .get_group(chat_id)
        .await
        .ok()
        .flatten()
        .map(|g| g.queue)
        .unwrap_or_default();
    if queue_list.is_empty() {
        drop(_guard);
        answer_callback(state, query, Some("⚠️ صف خالی است."), true).await;
        return Ok(());
    }
    let next_track = queue_list.remove(0);
    let next_playable = if next_track.cinema_meta.is_some() {
        crate::cinema::prepare_cinema_playback_url(state, &next_track.path, None).await
    } else {
        next_track.path.clone()
    };
    let prev_permit = {
        state
            .current_playing
            .read()
            .await
            .get(&chat_id)
            .and_then(|c| c.video_permit.clone())
    };
    let (effective_video, next_permit, next_profile) =
        acquire_or_reuse_video_permit(state, prev_permit.clone(), next_track.has_video);
    {
        let mut map = state.current_playing.write().await;
        if let Some(entry) = map.get_mut(&chat_id) {
            entry.suppress_end_until = now_unix_f64() + 2.0;
        }
    }
    if let Err(e) = play_with_retry_at_profile(
        state,
        chat_id,
        &next_playable,
        Duration::ZERO,
        false,
        Some(next_profile),
    )
    .await
    {
        if prev_permit.is_none()
            && let Some(p) = next_permit
        {
            p.release();
        }
        drop(_guard);
        return Err(e);
    }
    let _ = state.db.set_group_queue(chat_id, &queue_list).await;

    let prev_path = {
        state
            .current_playing
            .read()
            .await
            .get(&chat_id)
            .map(|c| c.path.clone())
    };
    let new_run_id = next_run_id();
    let req_mention = next_track
        .requester_name
        .clone()
        .unwrap_or_else(|| String::from("کاربر"));
    let title_for_panel = if next_track.title.is_empty() {
        String::from("فایل مدیا")
    } else {
        next_track.title.clone()
    };
    let active_hid = state
        .resolve_helper_for_chat(chat_id)
        .await
        .map(|h| h.user_id)
        .unwrap_or(0);
    let heading = String::from("در حال پخش از صف");
    let pb = PlaybackState {
        path: next_playable.clone(),
        title: next_track.title.clone(),
        duration: next_track.duration,
        size_str: next_track
            .size_str
            .clone()
            .unwrap_or_else(|| String::from("Queue")),
        started_at: Instant::now(),
        start_unix: now_unix_f64(),
        offset: 0,
        panel_msg_id: None,
        panel_collapsed: false,
        panel_heading: heading.clone(),
        panel_source_label: String::from("پلتفرم"),
        panel_source_value: next_track.track_type.clone(),
        panel_requester_html: req_mention.clone(),
        helper_id: active_hid,
        is_muted: false,
        is_paused: false,
        volume: 100,
        speed: 1.0,
        is_looping: false,
        requester_id: next_track.requester_id,
        run_id: new_run_id,
        has_video: effective_video,
        download_url: next_track.download_url.clone(),
        telegram_source: None,
        legacy_file_id: next_track.file_id.clone(),
        platform_label: next_track.track_type.clone(),
        suppress_end_until: now_unix_f64() + 2.0,
        cinema_meta: next_track.cinema_meta.clone(),
        video_permit: next_permit,
    };
    {
        state.current_playing.write().await.insert(chat_id, pb);
    }
    drop(_guard);

    answer_callback(state, query, Some("✅"), false).await;
    if let Some(ref cur_path) = prev_path
        && !cur_path.is_empty()
        && cur_path != &next_playable
        && Path::new(cur_path).exists()
    {
        let _ = tokio::fs::remove_file(cur_path).await;
    }
    if msg_id != 0 {
        delete_chat_messages(&state.bot, chat_id, &[msg_id]).await;
    }

    let rows = player_rows(
        chat_id,
        next_track.duration,
        0,
        false,
        100,
        false,
        false,
        queue_list.len(),
        next_track.duration >= 3600,
    );
    if let Some(pid) = send_player_panel(
        state,
        chat_id,
        ReplyTarget::none(),
        "در حال پخش از صف",
        &title_for_panel,
        "پلتفرم",
        &next_track.track_type,
        &req_mention,
        &rows,
    )
    .await
    {
        let mut map = state.current_playing.write().await;
        if let Some(entry) = map.get_mut(&chat_id)
            && entry.run_id == new_run_id
        {
            entry.panel_msg_id = Some(pid);
        }
    }
    spawn_panel_progress_updater(state.clone(), chat_id, new_run_id);
    Ok(())
}

fn alert_text(s: &str) -> String {
    let plain = strip_rich_to_plain(s);
    let trimmed = plain.trim();
    if trimmed.len() <= 180 {
        return trimmed.to_string();
    }
    let mut end = 177;
    while end > 0 && !trimmed.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", trimmed[..end].trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_player_command_and_callback_regexes() {
        assert!(INSTALL_RE.is_match("نصب"));
        assert!(INSTALL_RE.is_match("/nasb"));
        assert!(CONFIG_RE.is_match("پیکربندی"));
        assert!(PLAY_MEDIA_RE.is_match("پخش"));
        assert!(PLAY_MEDIA_RE.is_match("Play"));
        assert!(PLAYER_CB_RE.is_match("pause_-100123"));
        assert!(PLAYER_CB_RE.is_match("looptoggle_-100123"));
        assert!(PLAYER_CB_RE.is_match("fw30_-100123"));
    }

    #[test]
    fn alert_text_strips_html_and_clamps_utf8() {
        let html = "<h4>⚠️ خطا</h4><p>یک خطای <b>طولانی</b> با متن فارسی بسیار مفصل ".repeat(10);
        let out = alert_text(&html);
        assert!(!out.contains('<'));
        assert!(!out.contains('>'));
        assert!(out.len() <= 180);
    }
}
