use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use ferogram::{
    tl,
    update::{CallbackQuery, IncomingMessage},
};
use regex::Regex;

use crate::bot_api::{ReplyTarget, RichMediaAttachment, get_user_profile_photo_file_id};
use crate::emoji::{self, tag};
use crate::format::{friendly_error, html_mention, peer_to_bot_id};
use crate::markups::{Btn, add_helper_rows, player_rows, replay_rows};
use crate::media;
use crate::state::{AppState, PlaybackState, now_unix_f64};
use crate::telegram_helpers::{
    acquire_or_reuse_video_permit, answer_callback, check_join_status, close_telegram_group_call,
    delete_chat_messages, edit_player_panel_card, ensure_helper_ready, fetch_single_user,
    has_group_player_permission, inspect_channel_member, join_assistant_to_chat, next_run_id,
    play_with_retry_at_profile, promote_helper_member, resolve_helper_user, safe_edit_markup,
    safe_edit_rich, safe_reply_rich, safe_reply_rich_with_media, send_player_panel,
    spawn_panel_progress_updater, unban_helper_if_banned, user_display_mention,
};

static QUEUE_ON_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^(لیست انتظار فعال|Queue On)$").unwrap());
static QUEUE_OFF_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^(لیست انتظار غیرفعال|Queue Off)$").unwrap());
static QUEUE_LIST_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^(صف|Queue|QueueList)$").unwrap());
static SKIP_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(بعدی|next|skip)$").unwrap());
static LOOP_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^(تکرار|loop)(?:\s+(.+))?$").unwrap());
static PAUSE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(pause|مکث)$").unwrap());
static RESUME_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(resume|ادامه)$").unwrap());
static STOP_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^(stop|end|اتمام|توقف)$").unwrap());
static MUTE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(mute|بیصدا|میوت)$").unwrap());
static UNMUTE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^(unmute|صدا|باصدا)$").unwrap());
static VOLUME_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^(افزایش صدا|کاهش صدا|vol|volume|صدا)\s+(\d+)$").unwrap());
static START_CALL_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^(شروع کال|start call)$").unwrap());
static CLOSE_CALL_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^(بستن کال|close call)$").unwrap());
static PING_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^(ping|پینگ|آنلاینی|spector|Online)$").unwrap());
static ID_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(id|آیدی|ایدی)$").unwrap());
static SEEK_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^(جلو|عقب|seek)\s+(\d+)$").unwrap());
static ADD_HELPER_TXT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^(افزودن هلپر|add helper)$").unwrap());
static CLOSE_CB_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(close|openpanel)_(-?\d+)$").unwrap());

pub async fn update_interface(state: &Arc<AppState>, chat_id: i64, force: bool) {
    let snap = {
        let map = state.current_playing.read().await;
        let Some(d) = map.get(&chat_id) else {
            return;
        };
        d.clone()
    };
    let Some(msg_id) = snap.panel_msg_id else {
        return;
    };
    if snap.panel_collapsed {
        return;
    }
    let elapsed = if snap.is_paused {
        snap.offset as f64
    } else {
        snap.started_at.elapsed().as_secs_f64() * snap.speed + snap.offset as f64
    };
    let queue_len = state
        .db
        .get_group(chat_id)
        .await
        .ok()
        .flatten()
        .map(|g| g.queue.len())
        .unwrap_or(0);
    let rows = player_rows(
        chat_id,
        snap.duration,
        elapsed.max(0.0) as i64,
        snap.is_muted,
        snap.volume,
        snap.is_paused,
        snap.is_looping,
        queue_len,
        snap.duration >= 3600,
    );
    safe_edit_markup(state, chat_id, msg_id, &rows, force).await;
}

async fn require_group_control(
    state: &Arc<AppState>,
    chat_id: i64,
    user_id: i64,
    reply: ReplyTarget,
    allow_requester: bool,
) -> bool {
    if !state.db.is_group_installed(chat_id).await {
        return false;
    }
    if !check_join_status(state, Some(chat_id), user_id, reply, true, false).await {
        return false;
    }
    if has_group_player_permission(state, chat_id, user_id, allow_requester).await {
        return true;
    }
    safe_reply_rich(
        state,
        chat_id,
        reply,
        format!(
            "<h4>{} عدم دسترسی</h4><p>فقط ادمین های پلیر، معاون یا مالک گروه و سودوها می توانند این بخش را مدیریت کنند.</p>",
            tag(emoji::BAN)
        ),
        None,
    )
    .await;
    false
}

pub async fn handle_message(state: &Arc<AppState>, msg: &IncomingMessage) -> bool {
    let Some(text) = msg.text().map(str::trim) else {
        return false;
    };
    if !msg.is_any_group() {
        return false;
    }
    let Some(user_id) = msg.sender_user_id() else {
        return false;
    };
    let Some(chat_id) = msg.peer_id().map(peer_to_bot_id) else {
        return false;
    };
    let reply = ReplyTarget::from_msg(msg);

    if QUEUE_ON_RE.is_match(text) {
        if !require_group_control(state, chat_id, user_id, reply, false).await {
            return true;
        }
        let _ = state.db.set_group_queue_mode(chat_id, true).await;
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!(
                "<h4>{} لیست انتظار</h4><p>لیست انتظار برای این گروه <b>فعال</b> شد.</p>",
                tag(emoji::NOTE)
            ),
            None,
        )
        .await;
        return true;
    }

    if QUEUE_OFF_RE.is_match(text) {
        if !require_group_control(state, chat_id, user_id, reply, false).await {
            return true;
        }
        let _ = state.db.set_group_queue_mode(chat_id, false).await;
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!(
                "<h4>{} لیست انتظار</h4><p>لیست انتظار برای این گروه <b>غیرفعال</b> شد.</p>",
                tag(emoji::NOTE)
            ),
            None,
        )
        .await;
        return true;
    }

    if QUEUE_LIST_RE.is_match(text) {
        if !state.db.is_group_installed(chat_id).await {
            return false;
        }
        if !check_join_status(state, Some(chat_id), user_id, reply, true, false).await {
            return true;
        }
        let queue_list = state
            .db
            .get_group(chat_id)
            .await
            .ok()
            .flatten()
            .map(|g| g.queue)
            .unwrap_or_default();
        if queue_list.is_empty() {
            safe_reply_rich(
                state,
                chat_id,
                reply,
                format!(
                    "<h4>{} صف پخش</h4><p>صف در حال حاضر خالی است.</p>",
                    tag(emoji::NOTE)
                ),
                None,
            )
            .await;
            return true;
        }
        let names: Vec<String> = queue_list
            .into_iter()
            .map(|q| {
                if q.title.is_empty() {
                    String::from("فایل مدیا")
                } else {
                    q.title
                }
            })
            .collect();
        let html = crate::texts::queue_list_html(&names);
        safe_reply_rich(state, chat_id, reply, html, None).await;
        return true;
    }

    if SKIP_RE.is_match(text) {
        if !require_group_control(state, chat_id, user_id, reply, true).await {
            return true;
        }
        tracing::info!("Group control command chat={chat_id} uid={user_id} cmd=skip");
        if state.current_playing.read().await.get(&chat_id).is_none() {
            safe_reply_rich(
                state,
                chat_id,
                reply,
                format!(
                    "<h4>{} وضعیت پخش</h4><p>در حال حاضر پخشی وجود ندارد.</p>",
                    tag(emoji::STOP)
                ),
                None,
            )
            .await;
            return true;
        }
        let lock = state.chat_lock(chat_id).await;
        let _guard = lock.lock().await;
        let cur = { state.current_playing.read().await.get(&chat_id).cloned() };
        let Some(cur) = cur else {
            drop(_guard);
            safe_reply_rich(
                state,
                chat_id,
                reply,
                format!(
                    "<h4>{} وضعیت پخش</h4><p>در حال حاضر پخشی وجود ندارد.</p>",
                    tag(emoji::STOP)
                ),
                None,
            )
            .await;
            return true;
        };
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
            safe_reply_rich(
                state,
                chat_id,
                reply,
                format!(
                    "<h4>{} رسانه بعدی</h4><p>صف خالی است؛ رسانه دیگری برای پخش وجود ندارد.</p>",
                    tag(emoji::FAST_FORWARD)
                ),
                None,
            )
            .await;
            return true;
        }
        let next_track = queue_list.remove(0);
        let next_playable = if next_track.cinema_meta.is_some() {
            crate::cinema::prepare_cinema_playback_url(state, &next_track.path, None).await
        } else {
            next_track.path.clone()
        };
        let (effective_video, next_permit, next_profile) = acquire_or_reuse_video_permit(
            state,
            cur.video_permit.clone(),
            next_track.has_video,
        );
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
            if !cur.has_video
                && let Some(p) = next_permit
            {
                p.release();
            }
            drop(_guard);
            safe_reply_rich(
                state,
                chat_id,
                reply,
                friendly_error(&e, "پخش رسانه بعدی"),
                None,
            )
            .await;
            return true;
        }
        let _ = state.db.set_group_queue(chat_id, &queue_list).await;
        let new_run_id = next_run_id();
        let title = if next_track.title.is_empty() {
            String::from("فایل مدیا")
        } else {
            next_track.title.clone()
        };
        let req_mention = next_track
            .requester_name
            .clone()
            .unwrap_or_else(|| String::from("کاربر"));
        let active_helper_id = state
            .resolve_helper_for_chat(chat_id)
            .await
            .map(|h| h.user_id)
            .unwrap_or(0);
        let new_state = PlaybackState {
            path: next_playable.clone(),
            title: title.clone(),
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
            panel_heading: String::from("در حال پخش از صف"),
            panel_source_label: String::from("پلتفرم"),
            panel_source_value: next_track.track_type.clone(),
            panel_requester_html: req_mention.clone(),
            helper_id: active_helper_id,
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
            state
                .current_playing
                .write()
                .await
                .insert(chat_id, new_state);
        }
        drop(_guard);

        if !cur.path.is_empty() && cur.path != next_playable && Path::new(&cur.path).exists() {
            let _ = tokio::fs::remove_file(&cur.path).await;
        }
        crate::telegram_helpers::save_cinema_bookmark_if_applicable(state, chat_id, &cur).await;
        if let Some(mid) = cur.panel_msg_id {
            delete_chat_messages(&state.bot, chat_id, &[mid]).await;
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
            reply,
            "در حال پخش از صف",
            &title,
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
        return true;
    }

    if let Some(caps) = LOOP_RE.captures(text) {
        if !require_group_control(state, chat_id, user_id, reply, true).await {
            return true;
        }
        tracing::info!("Group control command chat={chat_id} uid={user_id} cmd=loop");
        let lock = state.chat_lock(chat_id).await;
        let _guard = lock.lock().await;
        if state.current_playing.read().await.contains_key(&chat_id) {
            let queue_list = state
                .db
                .get_group(chat_id)
                .await
                .ok()
                .flatten()
                .map(|g| g.queue)
                .unwrap_or_default();
            if !queue_list.is_empty() {
                drop(_guard);
                safe_reply_rich(
                    state,
                    chat_id,
                    reply,
                    format!(
                        "<h4>{} تکرار پخش</h4><p>به دلیل وجود رسانه در صف، حالت تکرار غیرفعال است.</p>",
                        tag(emoji::REPEAT)
                    ),
                    None,
                )
                .await;
                return true;
            }
            let arg = caps.get(2).map(|m| m.as_str().trim().to_lowercase());
            let new_loop = {
                let mut map = state.current_playing.write().await;
                let Some(entry) = map.get_mut(&chat_id) else {
                    return true;
                };
                match arg.as_deref() {
                    Some("on") | Some("روشن") | Some("فعال") => entry.is_looping = true,
                    Some("off") | Some("خاموش") | Some("غیرفعال") => {
                        entry.is_looping = false
                    }
                    _ => entry.is_looping = !entry.is_looping,
                }
                entry.is_looping
            };
            drop(_guard);
            let html = if new_loop {
                format!(
                    "<h4>{} حالت تکرار</h4><p>تکرار پخش <b>روشن</b> شد.</p>",
                    tag(emoji::REPEAT)
                )
            } else {
                format!(
                    "<h4>{} حالت تکرار</h4><p>تکرار پخش <b>خاموش</b> شد.</p>",
                    tag(emoji::REPEAT)
                )
            };
            safe_reply_rich(state, chat_id, reply, html, None).await;
            update_interface(state, chat_id, false).await;
        } else {
            drop(_guard);
            safe_reply_rich(
                state,
                chat_id,
                reply,
                format!(
                    "<h4>{} وضعیت پخش</h4><p>در حال حاضر پخشی وجود ندارد.</p>",
                    tag(emoji::STOP)
                ),
                None,
            )
            .await;
        }
        return true;
    }

    if PAUSE_RE.is_match(text) {
        if !require_group_control(state, chat_id, user_id, reply, true).await {
            return true;
        }
        tracing::info!("Group control command chat={chat_id} uid={user_id} cmd=pause");
        let lock = state.chat_lock(chat_id).await;
        let _guard = lock.lock().await;
        let already = {
            state
                .current_playing
                .read()
                .await
                .get(&chat_id)
                .map(|d| d.is_paused)
        };
        match already {
            None => {
                drop(_guard);
                safe_reply_rich(
                    state,
                    chat_id,
                    reply,
                    format!(
                        "<h4>{} وضعیت پخش</h4><p>در حال حاضر پخشی وجود ندارد.</p>",
                        tag(emoji::STOP)
                    ),
                    None,
                )
                .await;
            }
            Some(true) => {
                drop(_guard);
                safe_reply_rich(
                    state,
                    chat_id,
                    reply,
                    format!(
                        "<h4>{} توقف موقت</h4><p>پخش از قبل متوقف شده است.</p>",
                        tag(emoji::PAUSE)
                    ),
                    None,
                )
                .await;
            }
            Some(false) => {
                if let Err(e) = state.calls_for_chat(chat_id).await.pause(chat_id).await {
                    drop(_guard);
                    safe_reply_rich(
                        state,
                        chat_id,
                        reply,
                        friendly_error(&e.to_string(), "مکث پخش"),
                        None,
                    )
                    .await;
                    return true;
                }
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
                safe_reply_rich(
                    state,
                    chat_id,
                    reply,
                    format!(
                        "<h4>{} توقف موقت</h4><p>پخش به صورت موقت متوقف شد.</p>",
                        tag(emoji::PAUSE)
                    ),
                    None,
                )
                .await;
                update_interface(state, chat_id, false).await;
            }
        }
        return true;
    }

    if RESUME_RE.is_match(text) {
        if !require_group_control(state, chat_id, user_id, reply, true).await {
            return true;
        }
        tracing::info!("Group control command chat={chat_id} uid={user_id} cmd=resume");
        let lock = state.chat_lock(chat_id).await;
        let _guard = lock.lock().await;
        let paused = {
            state
                .current_playing
                .read()
                .await
                .get(&chat_id)
                .map(|d| d.is_paused)
        };
        match paused {
            None => {
                drop(_guard);
                safe_reply_rich(
                    state,
                    chat_id,
                    reply,
                    format!(
                        "<h4>{} وضعیت پخش</h4><p>در حال حاضر پخشی وجود ندارد.</p>",
                        tag(emoji::STOP)
                    ),
                    None,
                )
                .await;
            }
            Some(false) => {
                drop(_guard);
                safe_reply_rich(
                    state,
                    chat_id,
                    reply,
                    format!(
                        "<h4>{} وضعیت پخش</h4><p>پخش از قبل در حال اجراست.</p>",
                        tag(emoji::PLAY)
                    ),
                    None,
                )
                .await;
            }
            Some(true) => {
                if let Err(e) = state.calls_for_chat(chat_id).await.resume(chat_id).await {
                    drop(_guard);
                    safe_reply_rich(
                        state,
                        chat_id,
                        reply,
                        friendly_error(&e.to_string(), "ادامه پخش"),
                        None,
                    )
                    .await;
                    return true;
                }
                {
                    let mut map = state.current_playing.write().await;
                    if let Some(d) = map.get_mut(&chat_id) {
                        d.is_paused = false;
                        d.started_at = Instant::now();
                    }
                }
                drop(_guard);
                safe_reply_rich(
                    state,
                    chat_id,
                    reply,
                    format!(
                        "<h4>{} ادامه پخش</h4><p>پخش دوباره از سر گرفته شد.</p>",
                        tag(emoji::PLAY)
                    ),
                    None,
                )
                .await;
                update_interface(state, chat_id, false).await;
            }
        }
        return true;
    }

    if STOP_RE.is_match(text) {
        if !require_group_control(state, chat_id, user_id, reply, true).await {
            return true;
        }
        tracing::info!("Group control command chat={chat_id} uid={user_id} cmd=stop");
        let outcome = crate::telegram_helpers::stop_chat_playback(state, chat_id).await;
        if let Some(ref err) = outcome.leave_error {
            tracing::warn!("Group stop leave failed in {chat_id}: {err}");
        }
        if let Some(d) = outcome.stopped {
            if let Some(mid) = d.panel_msg_id {
                delete_chat_messages(&state.bot, chat_id, &[mid]).await;
            }
            safe_reply_rich(
                state,
                chat_id,
                reply,
                format!(
                    "<h4>{} توقف کامل</h4><p>پخش متوقف شد و صف انتظار پاک سازی گردید.</p>",
                    tag(emoji::STOP)
                ),
                None,
            )
            .await;
        } else if outcome.left_call || outcome.had_call_token {
            safe_reply_rich(
                state,
                chat_id,
                reply,
                format!(
                    "<h4>{} توقف کامل</h4><p>ربات از ویس چت خارج شد و صف انتظار پاک سازی گردید.</p>",
                    tag(emoji::STOP)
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
                    "<h4>{} وضعیت پخش</h4><p>در حال حاضر پخشی وجود ندارد.</p>",
                    tag(emoji::STOP)
                ),
                None,
            )
            .await;
        }
        return true;
    }

    if MUTE_RE.is_match(text) {
        if !require_group_control(state, chat_id, user_id, reply, true).await {
            return true;
        }
        tracing::info!("Group control command chat={chat_id} uid={user_id} cmd=mute");
        let lock = state.chat_lock(chat_id).await;
        let _guard = lock.lock().await;
        if state.current_playing.read().await.contains_key(&chat_id) {
            if let Err(e) = state.calls_for_chat(chat_id).await.mute(chat_id).await {
                drop(_guard);
                safe_reply_rich(
                    state,
                    chat_id,
                    reply,
                    friendly_error(&e.to_string(), "بیصدا کردن"),
                    None,
                )
                .await;
                return true;
            }
            {
                let mut map = state.current_playing.write().await;
                if let Some(d) = map.get_mut(&chat_id) {
                    d.is_muted = true;
                }
            }
            drop(_guard);
            safe_reply_rich(
                state,
                chat_id,
                reply,
                format!(
                    "<h4>{} وضعیت صدا</h4><p>صدای ربات در ویس چت <b>بی صدا</b> شد.</p>",
                    tag(emoji::MUTE)
                ),
                None,
            )
            .await;
            update_interface(state, chat_id, false).await;
        } else {
            drop(_guard);
            safe_reply_rich(
                state,
                chat_id,
                reply,
                format!(
                    "<h4>{} وضعیت پخش</h4><p>در حال حاضر پخشی وجود ندارد.</p>",
                    tag(emoji::STOP)
                ),
                None,
            )
            .await;
        }
        return true;
    }

    if UNMUTE_RE.is_match(text) {
        if !require_group_control(state, chat_id, user_id, reply, true).await {
            return true;
        }
        tracing::info!("Group control command chat={chat_id} uid={user_id} cmd=unmute");
        let lock = state.chat_lock(chat_id).await;
        let _guard = lock.lock().await;
        if state.current_playing.read().await.contains_key(&chat_id) {
            if let Err(e) = state.calls_for_chat(chat_id).await.unmute(chat_id).await {
                drop(_guard);
                safe_reply_rich(
                    state,
                    chat_id,
                    reply,
                    friendly_error(&e.to_string(), "باصدا کردن"),
                    None,
                )
                .await;
                return true;
            }
            {
                let mut map = state.current_playing.write().await;
                if let Some(d) = map.get_mut(&chat_id) {
                    d.is_muted = false;
                }
            }
            drop(_guard);
            safe_reply_rich(
                state,
                chat_id,
                reply,
                format!(
                    "<h4>{} وضعیت صدا</h4><p>صدای ربات در ویس چت <b>باصدا</b> شد.</p>",
                    tag(emoji::VOL_UP)
                ),
                None,
            )
            .await;
            update_interface(state, chat_id, false).await;
        } else {
            drop(_guard);
            safe_reply_rich(
                state,
                chat_id,
                reply,
                format!(
                    "<h4>{} وضعیت پخش</h4><p>در حال حاضر پخشی وجود ندارد.</p>",
                    tag(emoji::STOP)
                ),
                None,
            )
            .await;
        }
        return true;
    }

    if let Some(caps) = VOLUME_RE.captures(text) {
        if !require_group_control(state, chat_id, user_id, reply, true).await {
            return true;
        }
        tracing::info!("Group control command chat={chat_id} uid={user_id} cmd=volume");
        let lock = state.chat_lock(chat_id).await;
        let _guard = lock.lock().await;
        if state.current_playing.read().await.contains_key(&chat_id) {
            let vol: i32 = caps[2].parse::<i32>().unwrap_or(100).clamp(0, 200);
            let helper_id = state
                .resolve_helper_for_chat(chat_id)
                .await
                .map(|h| h.user_id)
                .unwrap_or(0);
            if let Err(e) = state
                .calls_for_chat(chat_id)
                .await
                .set_volume(chat_id, helper_id, vol * 100)
                .await
            {
                drop(_guard);
                safe_reply_rich(
                    state,
                    chat_id,
                    reply,
                    friendly_error(&e.to_string(), "تغییر صدا"),
                    None,
                )
                .await;
                return true;
            }
            {
                let mut map = state.current_playing.write().await;
                if let Some(d) = map.get_mut(&chat_id) {
                    d.volume = vol;
                }
            }
            drop(_guard);
            safe_reply_rich(
                state,
                chat_id,
                reply,
                format!(
                    "<h4>{} تنظیم صدا</h4><p>حجم صدا روی <b>{vol}%</b> تنظیم شد.</p>",
                    tag(emoji::VOL_UP)
                ),
                None,
            )
            .await;
            update_interface(state, chat_id, false).await;
        } else {
            drop(_guard);
            safe_reply_rich(
                state,
                chat_id,
                reply,
                format!(
                    "<h4>{} وضعیت پخش</h4><p>در حال حاضر پخشی وجود ندارد.</p>",
                    tag(emoji::STOP)
                ),
                None,
            )
            .await;
        }
        return true;
    }

    if START_CALL_RE.is_match(text) {
        if !require_group_control(state, chat_id, user_id, reply, false).await {
            return true;
        }
        tracing::info!("Group control command chat={chat_id} uid={user_id} cmd=start_call");
        let lock = state.chat_lock(chat_id).await;
        let _guard = lock.lock().await;
        let (ok, err_text, show_btn) = ensure_helper_ready(state, chat_id, true).await;
        if !ok {
            drop(_guard);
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
        let silence_path = state.config.silence_audio_path();
        if let Err(e) = media::ensure_silence_audio(&silence_path).await {
            drop(_guard);
            safe_reply_rich(
                state,
                chat_id,
                reply,
                friendly_error(&e.to_string(), "ساخت فایل سکوت"),
                None,
            )
            .await;
            return true;
        }
        let token = next_run_id();
        state.call_tokens.write().await.insert(chat_id, token);
        let silence_str = silence_path.to_string_lossy().to_string();
        if let Err(e) = play_with_retry_at_profile(
            state,
            chat_id,
            &silence_str,
            Duration::ZERO,
            false,
            Some(tgcalls::VideoProfile::audio_only()),
        )
        .await
        {
            state.call_tokens.write().await.remove(&chat_id);
            drop(_guard);
            safe_reply_rich(
                state,
                chat_id,
                reply,
                friendly_error(&e, "ورود به ویس چت"),
                None,
            )
            .await;
            return true;
        }
        drop(_guard);
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!(
                "<h4>{} اتصال به ویس چت</h4><p>ربات با موفقیت وارد کال شد. <i>(انتظار خودکار: ۱ دقیقه)</i></p>",
                tag(emoji::CALL)
            ),
            None,
        )
        .await;
        let state_bg = state.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(60)).await;
            let lock = state_bg.chat_lock(chat_id).await;
            let _guard = lock.lock().await;
            let token_match =
                state_bg.call_tokens.read().await.get(&chat_id).copied() == Some(token);
            let is_playing = state_bg.current_playing.read().await.contains_key(&chat_id);
            if token_match && !is_playing {
                let calls = state_bg.calls_for_chat(chat_id).await;
                if matches!(
                    tokio::time::timeout(Duration::from_secs(15), calls.leave(chat_id)).await,
                    Ok(Ok(()))
                ) {
                    state_bg.call_tokens.write().await.remove(&chat_id);
                    drop(_guard);
                    let _ = safe_reply_rich(
                        &state_bg,
                        chat_id,
                        reply,
                        format!(
                            "<h4>{} خروج خودکار از ویس چت</h4><p>به دلیل عدم پخش رسانه تا پایان مهلت ۱ دقیقه، ربات از کال خارج شد.</p>",
                            tag(emoji::DOOR)
                        ),
                        None,
                    )
                    .await;
                }
            }
        });
        return true;
    }

    if CLOSE_CALL_RE.is_match(text) {
        if !require_group_control(state, chat_id, user_id, reply, false).await {
            return true;
        }
        tracing::info!("Group control command chat={chat_id} uid={user_id} cmd=close_call");
        state.call_tokens.write().await.remove(&chat_id);
        let mut had_playback = false;
        let mut left_ok = false;
        let removed = {
            let lock = state.chat_lock(chat_id).await;
            let _guard = lock.lock().await;
            let calls = state.calls_for_chat(chat_id).await;
            let removed = { state.current_playing.write().await.remove(&chat_id) };
            if matches!(
                tokio::time::timeout(Duration::from_secs(15), calls.leave(chat_id)).await,
                Ok(Ok(()))
            ) {
                left_ok = true;
            }
            let _ = tokio::time::timeout(
                Duration::from_secs(5),
                state.db.clear_group_queue(chat_id),
            )
            .await;
            removed
        };
        if let Some(d) = removed {
            had_playback = true;
            crate::telegram_helpers::save_cinema_bookmark_if_applicable(state, chat_id, &d).await;
            if !d.path.is_empty() && Path::new(&d.path).exists() {
                let _ = tokio::fs::remove_file(&d.path).await;
            }
            if let Some(mid) = d.panel_msg_id {
                delete_chat_messages(&state.bot, chat_id, &[mid]).await;
            }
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

        match close_telegram_group_call(state, chat_id).await {
            Ok(true) => {
                safe_reply_rich(
                    state,
                    chat_id,
                    reply,
                    format!(
                        "<h4>{} پایان ویس چت</h4><p>ویس چت گروه بسته شد و صف پخش پاک سازی گردید.</p>",
                        tag(emoji::DOOR)
                    ),
                    None,
                )
                .await;
            }
            Ok(false) => {
                let html = if had_playback || left_ok {
                    format!(
                        "<h4>{} خروج از تماس</h4><p>تماس بسته شد و صف پخش پاک سازی گردید.</p>",
                        tag(emoji::DOOR)
                    )
                } else {
                    format!(
                        "<h4>{} وضعیت ویس چت</h4><p>ویس چت فعالی در گروه باز نیست؛ صف پاک سازی شد.</p>",
                        tag(emoji::CALL)
                    )
                };
                safe_reply_rich(state, chat_id, reply, html, None).await;
            }
            Err(e) => {
                let low = e.to_lowercase();
                if low.contains("groupcall_forbidden")
                    || low.contains("chat_admin_required")
                    || low.contains("right_forbidden")
                {
                    safe_reply_rich(
                        state,
                        chat_id,
                        reply,
                        format!(
                            "<h4>{} کمبود دسترسی هلپر</h4><p>ربات از پخش خارج شد ولی هلپر دسترسی <b>مدیریت ویس چت</b> برای بستن کال در گروه را ندارد؛ لطفا ربات را فول ادمین کنید.</p>",
                            tag(emoji::LOCK)
                        ),
                        None,
                    )
                    .await;
                } else {
                    safe_reply_rich(state, chat_id, reply, friendly_error(&e, "بستن ویس چت"), None)
                        .await;
                }
            }
        }
        return true;
    }

    if PING_RE.is_match(text) {
        if !state.db.is_group_installed(chat_id).await
            && !crate::handlers::owner::is_sudo(state, user_id).await
        {
            return false;
        }
        if !check_join_status(state, Some(chat_id), user_id, reply, true, false).await {
            return true;
        }
        let start_t = Instant::now();
        let sent_id = safe_reply_rich(
            state,
            chat_id,
            reply,
            format!(
                "<h4>{} پلیر هم اکنون آنلاین است!</h4><p>در حال اندازه گیری زمان پاسخ گویی…</p>",
                tag(emoji::BOLT)
            ),
            None,
        )
        .await;
        let resp_ms = start_t.elapsed().as_secs_f64() * 1000.0;
        let now_unix = now_unix_f64();
        let msg_ts = f64::from(msg.date());
        let recv_ms = ((now_unix - msg_ts) * 1000.0).max(0.0);
        let proc_ms = resp_ms / 3.5;

        let state_bg = state.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(3)).await;
            let me_html = match state_bg.bot_user().await {
                Some(me) => html_mention(me.id, "پلیر هم اکنون آنلاین است"),
                None => String::from("پلیر هم اکنون آنلاین است"),
            };
            let card = crate::texts::ping_card_html(&me_html, proc_ms, resp_ms, recv_ms);
            if let Some(mid) = sent_id {
                safe_edit_rich(&state_bg, chat_id, mid, card, None, true).await;
            }
        });
        return true;
    }

    if ID_RE.is_match(text) {
        if !state.db.is_group_installed(chat_id).await
            && !crate::handlers::owner::is_sudo(state, user_id).await
        {
            return false;
        }
        if !check_join_status(state, Some(chat_id), user_id, reply, true, false).await {
            return true;
        }
        let voice_stats_raw = state
            .db
            .get_group(chat_id)
            .await
            .ok()
            .flatten()
            .map(|g| g.voice_stats)
            .unwrap_or_default();

        let mut target_uid = user_id;
        if let Some(rid) = msg.reply_to_message_id()
            && let Ok(msgs) = state.bot.get_messages(chat_id, &[rid]).await
            && let Some(replied) = msgs.into_iter().next()
            && let Some(uid) = replied.sender_user_id()
        {
            target_uid = uid;
        }
        let Some(target) = fetch_single_user(&state.bot, target_uid.into()).await else {
            safe_reply_rich(
                state,
                chat_id,
                reply,
                format!(
                    "<h4>{} خطای پروفایل</h4><p>مشخصات کاربر قابل دریافت نیست.</p>",
                    tag(emoji::CLOSE)
                ),
                None,
            )
            .await;
            return true;
        };

        let rank = resolve_user_rank(state, chat_id, target.id).await;
        let mention = user_display_mention(&target);
        let username = target
            .username
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(|u| format!("@{u}"))
            .unwrap_or_else(|| String::from("ندارد"));
        let dc_id = match &target.photo {
            Some(tl::enums::UserProfilePhoto::UserProfilePhoto(p)) => p.dc_id.to_string(),
            _ => String::from("نامشخص"),
        };

        let mut user_voice_stats: HashMap<String, i64> = voice_stats_raw
            .into_iter()
            .filter(|(k, _)| k != "global_total")
            .collect();

        let is_helper = state.helpers.read().await.contains_key(&target.id)
            || (!state.config.helper_username.is_empty()
                && target.username.as_deref().is_some_and(|u| {
                    u.trim_start_matches('@')
                        .eq_ignore_ascii_case(state.config.helper_username.trim_start_matches('@'))
                }));

        let user_seconds = if is_helper {
            0
        } else {
            user_voice_stats
                .get(&target.id.to_string())
                .copied()
                .unwrap_or(0)
        };
        let readable_voice_time = crate::format::format_hhmmss(user_seconds);
        let total_seconds: i64 = user_voice_stats.values().sum();
        let percentage = if total_seconds > 0 {
            (user_seconds as f64 / total_seconds as f64) * 100.0
        } else {
            0.0
        };
        let mut sorted_users: Vec<(String, i64)> = user_voice_stats.drain().collect();
        sorted_users.sort_by_key(|a| std::cmp::Reverse(a.1));
        let user_rank = if is_helper {
            String::from("-")
        } else {
            sorted_users
                .iter()
                .position(|(uid, _)| uid == &target.id.to_string())
                .map(|i| (i + 1).to_string())
                .unwrap_or_else(|| String::from("-"))
        };

        let id_copy_rows = vec![vec![Btn::copy_icon(
            emoji::CLIP,
            "کپی آیدی عددی",
            target.id.to_string(),
        )]];
        let avatar_fid =
            get_user_profile_photo_file_id(&state.http, &state.config.bot_token, target.id).await;
        if let Some(fid) = avatar_fid {
            let card = crate::texts::id_card_html(
                &mention,
                &username,
                &dc_id,
                target.id,
                rank,
                &readable_voice_time,
                percentage,
                &user_rank,
                true,
            );
            let media = [RichMediaAttachment::photo_ref("avatar", fid)];
            if safe_reply_rich_with_media(
                state,
                chat_id,
                reply,
                &card,
                &media,
                Some(&id_copy_rows),
            )
            .await
            .is_some()
            {
                return true;
            }
        }

        let card = crate::texts::id_card_html(
            &mention,
            &username,
            &dc_id,
            target.id,
            rank,
            &readable_voice_time,
            percentage,
            &user_rank,
            false,
        );
        safe_reply_rich(state, chat_id, reply, card, Some(&id_copy_rows)).await;
        return true;
    }

    if let Some(caps) = SEEK_RE.captures(text) {
        if !require_group_control(state, chat_id, user_id, reply, true).await {
            return true;
        }
        tracing::info!("Group control command chat={chat_id} uid={user_id} cmd=seek");
        let lock = state.chat_lock(chat_id).await;
        let _guard = lock.lock().await;
        let d = { state.current_playing.read().await.get(&chat_id).cloned() };
        let Some(d) = d else {
            drop(_guard);
            safe_reply_rich(
                state,
                chat_id,
                reply,
                format!(
                    "<h4>{} وضعیت پخش</h4><p>در حال حاضر پخشی وجود ندارد.</p>",
                    tag(emoji::STOP)
                ),
                None,
            )
            .await;
            return true;
        };
        let direction = caps[1].to_lowercase();
        let seconds: i64 = caps[2].parse().unwrap_or(0);
        let current_pos = if d.is_paused {
            d.offset
        } else {
            (d.started_at.elapsed().as_secs_f64() * d.speed) as i64 + d.offset
        };
        let mut new_pos = if direction == "جلو" {
            current_pos + seconds
        } else if direction == "عقب" {
            current_pos - seconds
        } else {
            seconds
        };
        if new_pos < 0 {
            new_pos = 0;
        }
        if d.duration > 0 && new_pos > d.duration {
            new_pos = (d.duration - 1).max(0);
        }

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
        if let Err(e) = calls
            .seek_with_profile(
                chat_id,
                &d.path,
                Duration::from_secs(new_pos as u64),
                seek_profile,
            )
            .await
        {
            drop(_guard);
            safe_reply_rich(
                state,
                chat_id,
                reply,
                friendly_error(&e.to_string(), "جابه جایی زمان"),
                None,
            )
            .await;
            return true;
        }
        if d.is_muted {
            let _ = calls.mute(chat_id).await;
        } else if d.volume != 100 {
            let helper_id = if d.helper_id != 0 {
                d.helper_id
            } else {
                state
                    .resolve_helper_for_chat(chat_id)
                    .await
                    .map(|h| h.user_id)
                    .unwrap_or(0)
            };
            if helper_id != 0 {
                let _ = calls.set_volume(chat_id, helper_id, d.volume * 100).await;
            }
        }
        {
            let mut map = state.current_playing.write().await;
            if let Some(entry) = map.get_mut(&chat_id) {
                entry.started_at = Instant::now();
                entry.offset = new_pos;
                entry.is_paused = false;
            }
        }
        drop(_guard);
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!(
                "<h4>{} جابه جایی زمان</h4><p>پخش به ثانیه <b>{new_pos}</b> منتقل شد.</p>",
                tag(emoji::RIGHT)
            ),
            None,
        )
        .await;
        update_interface(state, chat_id, false).await;
        return true;
    }

    if ADD_HELPER_TXT_RE.is_match(text) {
        if !state.db.is_group_installed(chat_id).await {
            return false;
        }
        if !check_join_status(state, Some(chat_id), user_id, reply, true, true).await {
            return true;
        }
        let is_bot_staff = crate::handlers::owner::is_sudo(state, user_id).await;
        let mem = match inspect_channel_member(&state.bot, chat_id, user_id).await {
            Ok(m) => m,
            Err(e) => {
                if is_bot_staff {
                    Default::default()
                } else {
                    safe_reply_rich(
                        state,
                        chat_id,
                        reply,
                        friendly_error(&e.to_string(), "بررسی دسترسی"),
                        None,
                    )
                    .await;
                    return true;
                }
            }
        };
        if !is_bot_staff && !mem.is_creator && !mem.is_admin {
            safe_reply_rich(
                state,
                chat_id,
                reply,
                format!(
                    "<h4>{} عدم دسترسی</h4><p>برای اجرای این دستور باید ادمین گروه باشید.</p>",
                    tag(emoji::BAN)
                ),
                None,
            )
            .await;
            return true;
        }
        let resolved_helper = if let Some(rt) = state.resolve_helper_for_chat(chat_id).await {
            fetch_single_user(&state.bot, rt.user_id.into()).await
        } else {
            None
        };
        let helper_user = match resolved_helper {
            Some(u) => u,
            None => match resolve_helper_user(state).await {
                Ok(u) => u,
                Err(_) => {
                    safe_reply_rich(
                        state,
                        chat_id,
                        reply,
                        format!(
                            "<h4>{} خطای هلپر</h4><p>اکانت هلپر یافت نشد.</p>",
                            tag(emoji::CLOSE)
                        ),
                        None,
                    )
                    .await;
                    return true;
                }
            },
        };
        match inspect_channel_member(&state.bot, chat_id, helper_user.id).await {
            Ok(hm) => {
                if hm.is_banned {
                    let (unbanned, err) =
                        unban_helper_if_banned(&state.bot, chat_id, helper_user.id).await;
                    if !unbanned {
                        safe_reply_rich(state, chat_id, reply, err.unwrap_or_default(), None).await;
                        return true;
                    }
                } else if hm.in_chat {
                    safe_reply_rich(
                        state,
                        chat_id,
                        reply,
                        format!(
                            "<h4>{} وضعیت هلپر</h4><p><b>ربات هلپر از قبل در گروه موجود است.</b></p>",
                            tag(emoji::CHECK)
                        ),
                        None,
                    )
                    .await;
                    if !hm.is_admin {
                        let _ =
                            promote_helper_member(&state.bot, chat_id, helper_user.id, true).await;
                    }
                    return true;
                }
            }
            Err(e) => {
                if !crate::telegram_helpers::is_rpc_named(&e, "USER_NOT_PARTICIPANT") {
                    safe_reply_rich(
                        state,
                        chat_id,
                        reply,
                        friendly_error(&e.to_string(), "بررسی وضعیت هلپر"),
                        None,
                    )
                    .await;
                    return true;
                }
            }
        }
        let status_id = safe_reply_rich(
            state,
            chat_id,
            reply,
            format!(
                "<h4>{} آماده سازی هلپر</h4><p>در حال بررسی و افزودن هلپر به گروه…</p>",
                tag(emoji::TIMER)
            ),
            None,
        )
        .await;
        let bot_id = state.bot_user().await.map(|u| u.id).unwrap_or(0);
        let me = inspect_channel_member(&state.bot, chat_id, bot_id)
            .await
            .unwrap_or_default();
        if !(me.is_admin && me.can_promote_members && me.can_invite_users) {
            if let Some(sid) = status_id {
                delete_chat_messages(&state.bot, chat_id, &[sid]).await;
            }
            safe_reply_rich(
                state,
                chat_id,
                ReplyTarget::from_msg(msg),
                format!(
                    "<h4>{} نیاز به دسترسی کامل</h4><p>ربات برای انجام این کار باید <b>فول ادمین</b> باشد (دسترسی افزودن و ارتقای اعضا).</p>",
                    tag(emoji::CLOSE)
                ),
                None,
            )
            .await;
            return true;
        }
        let (joined, join_err) = join_assistant_to_chat(state, chat_id, &helper_user).await;
        if !joined {
            if let Some(sid) = status_id {
                delete_chat_messages(&state.bot, chat_id, &[sid]).await;
            }
            safe_reply_rich(
                state,
                chat_id,
                ReplyTarget::from_msg(msg),
                join_err.unwrap_or_default(),
                None,
            )
            .await;
            return true;
        }
        match promote_helper_member(&state.bot, chat_id, helper_user.id, true).await {
            Ok(()) => {
                if let Some(sid) = status_id {
                    delete_chat_messages(&state.bot, chat_id, &[sid]).await;
                }
                safe_reply_rich(
                    state,
                    chat_id,
                    ReplyTarget::from_msg(msg),
                    format!(
                        "<h4>{} افزودن هلپر</h4><p><b>هلپر با موفقیت وارد گروه شد و ادمین گردید.</b></p>",
                        tag(emoji::CHECK)
                    ),
                    None,
                )
                .await;
            }
            Err(e) => {
                let s_err = e.to_string();
                let msg_out = if s_err.contains("RIGHT_FORBIDDEN")
                    || s_err.to_lowercase().contains("not enough rights")
                {
                    format!(
                        "<h4>{} کمبود دسترسی</h4><p>ربات دسترسی کافی ندارد؛ لطفا ربات را <b>فول ادمین</b> کنید.</p>",
                        tag(emoji::LOCK)
                    )
                } else {
                    friendly_error(&s_err, "ارتقای هلپر")
                };
                if let Some(sid) = status_id {
                    delete_chat_messages(&state.bot, chat_id, &[sid]).await;
                }
                safe_reply_rich(state, chat_id, ReplyTarget::from_msg(msg), msg_out, None).await;
            }
        }
        return true;
    }

    false
}

pub async fn collapse_player_panel(
    state: &Arc<AppState>,
    _query: &CallbackQuery,
    chat_id: i64,
    msg_id: i32,
    uid: i64,
) {
    let closer_html = match fetch_single_user(&state.bot, uid.into()).await {
        Some(u) => user_display_mention(&u),
        None => html_mention(uid, "کاربر"),
    };
    let title = {
        let mut map = state.current_playing.write().await;
        if let Some(d) = map.get_mut(&chat_id) {
            d.panel_collapsed = true;
            d.panel_msg_id = Some(msg_id);
            d.title.clone()
        } else {
            String::from("در حال حاضر پخشی وجود ندارد")
        }
    };
    let html = crate::texts::player_panel_closed_html(&title, &closer_html);
    let rows = vec![vec![Btn::cb_icon(
        emoji::PLAY,
        "باز کردن پنل",
        format!("openpanel_{chat_id}"),
    )]];
    safe_edit_rich(state, chat_id, msg_id, html, Some(&rows), true).await;
}

async fn reopen_player_panel(state: &Arc<AppState>, chat_id: i64, msg_id: i32) {
    let snap = {
        let mut map = state.current_playing.write().await;
        map.get_mut(&chat_id).map(|d| {
            d.panel_collapsed = false;
            d.panel_msg_id = Some(msg_id);
            d.clone()
        })
    };
    if let Some(snap) = snap {
        let elapsed = if snap.is_paused {
            snap.offset as f64
        } else {
            snap.started_at.elapsed().as_secs_f64() * snap.speed + snap.offset as f64
        };
        let queue_len = state
            .db
            .get_group(chat_id)
            .await
            .ok()
            .flatten()
            .map(|g| g.queue.len())
            .unwrap_or(0);
        let rows = player_rows(
            chat_id,
            snap.duration,
            elapsed.max(0.0) as i64,
            snap.is_muted,
            snap.volume,
            snap.is_paused,
            snap.is_looping,
            queue_len,
            true,
        );
        let heading = if snap.panel_heading.is_empty() {
            "در حال پخش"
        } else {
            snap.panel_heading.as_str()
        };
        let source_label = if snap.panel_source_label.is_empty() {
            "پلتفرم"
        } else {
            snap.panel_source_label.as_str()
        };
        let source_value = if snap.panel_source_value.is_empty() {
            snap.platform_label.as_str()
        } else {
            snap.panel_source_value.as_str()
        };
        let req_raw = if snap.panel_requester_html.is_empty() {
            "کاربر"
        } else {
            snap.panel_requester_html.as_str()
        };
        edit_player_panel_card(
            state,
            chat_id,
            msg_id,
            heading,
            &snap.title,
            source_label,
            source_value,
            req_raw,
            &rows,
        )
        .await;
        return;
    }

    if let Some(last) = state.replay_cache.read().await.get(&chat_id).cloned() {
        let dur_str = crate::format::format_duration(last.duration);
        let html = crate::texts::track_finished_html(&last.title, &last.size_str, &dur_str);
        let rows = replay_rows(chat_id);
        safe_edit_rich(state, chat_id, msg_id, html, Some(&rows), true).await;
    } else {
        safe_edit_rich(
            state,
            chat_id,
            msg_id,
            format!(
                "<h4>{} وضعیت پخش</h4><p>در حال حاضر پخشی در این گروه فعال نیست.</p>",
                tag(emoji::STOP)
            ),
            None,
            true,
        )
        .await;
    }
}

pub async fn handle_callback(state: &Arc<AppState>, query: &CallbackQuery) -> bool {
    let Some(data) = query.data() else {
        return false;
    };
    let Some(caps) = CLOSE_CB_RE.captures(data) else {
        return false;
    };
    let action = &caps[1];
    let chat_id: i64 = caps[2].parse().unwrap_or(0);
    let uid = query.user_id;
    if !has_group_player_permission(state, chat_id, uid, true).await {
        answer_callback(state, query, Some("⛔ شما دسترسی ندارید."), true).await;
        return true;
    }
    answer_callback(state, query, None, false).await;
    let Some(msg_id) = query.message_id else {
        return true;
    };
    if action == "close" {
        collapse_player_panel(state, query, chat_id, msg_id, uid).await;
    } else {
        reopen_player_panel(state, chat_id, msg_id).await;
    }
    true
}

async fn resolve_user_rank(state: &AppState, chat_id: i64, user_id: i64) -> &'static str {
    if user_id == state.config.sudo_id {
        return "نویسنده ربات";
    }
    if let Ok(owners) = state.db.get_id_list("owners", "owner_ids").await
        && owners.contains(&user_id)
    {
        return "مالک ربات";
    }
    if let Ok(vices) = state.db.get_id_list("vices", "vice_ids").await
        && vices.contains(&user_id)
    {
        return "معاون ربات";
    }
    if state.db.is_sudo_system_active().await.unwrap_or(false)
        && let Ok(sudoers) = state.db.get_id_list("sudoers", "sudo_ids").await
        && sudoers.contains(&user_id)
    {
        return "سودو";
    }
    let group_doc = state.db.get_group(chat_id).await.ok().flatten();
    let mem = inspect_channel_member(&state.bot, chat_id, user_id).await.ok();
    if mem.as_ref().is_some_and(|m| m.is_creator) {
        return "مالک گروه";
    }
    if let Some(ref g) = group_doc {
        if g.player_vices.contains(&user_id) {
            return "معاون پلیر گروه";
        }
        if g.player_admins.contains(&user_id) {
            return "ادمین پلیر گروه";
        }
    }
    if mem.as_ref().is_some_and(|m| m.is_admin) {
        return "مدیر گروه";
    }
    "کاربر عادی"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_control_command_regexes() {
        assert!(QUEUE_ON_RE.is_match("لیست انتظار فعال"));
        assert!(QUEUE_OFF_RE.is_match("Queue Off"));
        assert!(QUEUE_LIST_RE.is_match("صف"));
        assert!(SKIP_RE.is_match("بعدی"));
        assert!(LOOP_RE.is_match("تکرار روشن"));
        assert!(PAUSE_RE.is_match("مکث"));
        assert!(RESUME_RE.is_match("ادامه"));
        assert!(STOP_RE.is_match("توقف"));
        assert!(MUTE_RE.is_match("میوت"));
        assert!(UNMUTE_RE.is_match("باصدا"));
        assert!(VOLUME_RE.is_match("صدا 150"));
        assert!(VOLUME_RE.is_match("Volume 80"));
        assert!(SEEK_RE.is_match("جلو 30"));
        assert!(SEEK_RE.is_match("Seek 45"));
        assert!(START_CALL_RE.is_match("شروع کال"));
        assert!(CLOSE_CALL_RE.is_match("Close Call"));
        assert!(PING_RE.is_match("پینگ"));
        assert!(ID_RE.is_match("آیدی"));
        assert!(ADD_HELPER_TXT_RE.is_match("افزودن هلپر"));
        assert!(CLOSE_CB_RE.is_match("close_-100123456"));
        assert!(CLOSE_CB_RE.is_match("openpanel_-100123456"));
        let caps = CLOSE_CB_RE.captures("openpanel_-100998877").unwrap();
        assert_eq!(&caps[1], "openpanel");
        assert_eq!(&caps[2], "-100998877");
        assert!(STOP_RE.is_match(" توقف ".trim()));
        assert!(PAUSE_RE.is_match(" مکث\n".trim()));
        assert!(SEEK_RE.is_match("  جلو 30  ".trim()));
    }

    #[tokio::test]
    async fn scoped_playback_remove_does_not_deadlock_subsequent_read() {
        let current_playing: tokio::sync::RwLock<HashMap<i64, i64>> =
            tokio::sync::RwLock::new(HashMap::from([(-1004449456614, 7799530527)]));

        let result = tokio::time::timeout(Duration::from_secs(1), async {
            let calls_helper = { current_playing.read().await.get(&-1004449456614).copied() };
            let removed = { current_playing.write().await.remove(&-1004449456614) };
            let post_read = { current_playing.read().await.contains_key(&-1004449456614) };
            (calls_helper, removed, post_read)
        })
        .await
        .expect("scoped write removal must not deadlock follow-up reads");

        assert_eq!(result, (Some(7799530527), Some(7799530527), false));
    }
}
