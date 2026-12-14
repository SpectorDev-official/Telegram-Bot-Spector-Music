use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ferogram::{Client, InvocationError, tl};
use tracing::{error, info, warn};

use crate::bot_api::{self, BotApiError, ReplyTarget, RichMediaAttachment};
use crate::emoji::{self, tag};
use crate::format::{
    BotChatIdKind, classify_bot_chat_id, escape_html, format_duration, html_mention,
    peer_to_bot_id,
};
use crate::markups::{Btn, player_rows, replay_rows};
use crate::media;
use crate::state::{AppState, HelperRuntime, PlaybackState, VideoPermitSlot, now_unix_f64};
use crate::texts;

pub async fn user_mention_for(state: &AppState, user_id: i64) -> String {
    match fetch_single_user(&state.bot, user_id.into()).await {
        Some(u) => html_mention(u.id, u.first_name.as_deref().unwrap_or("کاربر")),
        None => html_mention(user_id, "کاربر"),
    }
}

pub fn flood_wait_secs(err: &InvocationError) -> Option<u64> {
    if let InvocationError::Rpc(rpc) = err
        && (rpc.name.contains("FLOOD_WAIT")
            || rpc.name.contains("SLOWMODE_WAIT")
            || rpc.code == 420)
    {
        return Some(u64::from(rpc.value.unwrap_or(5)));
    }
    None
}

pub fn is_rpc_named(err: &InvocationError, needle: &str) -> bool {
    if let InvocationError::Rpc(rpc) = err {
        return rpc.name.contains(needle);
    }
    err.to_string().contains(needle)
}

pub async fn safe_reply_rich(
    state: &AppState,
    chat_id: i64,
    reply: ReplyTarget,
    html: impl AsRef<str>,
    rows: Option<&[Vec<Btn>]>,
) -> Option<i32> {
    bot_api::send_rich_message(
        &state.http,
        &state.config.bot_token,
        chat_id,
        reply,
        html.as_ref(),
        &[],
        rows,
        false,
    )
    .await
}

pub async fn safe_send_rich(
    state: &AppState,
    chat_id: i64,
    html: impl AsRef<str>,
    rows: Option<&[Vec<Btn>]>,
) -> Option<i32> {
    bot_api::send_rich_message(
        &state.http,
        &state.config.bot_token,
        chat_id,
        ReplyTarget::default(),
        html.as_ref(),
        &[],
        rows,
        false,
    )
    .await
}

pub async fn safe_reply_rich_with_media(
    state: &AppState,
    chat_id: i64,
    reply: ReplyTarget,
    html: impl AsRef<str>,
    media: &[RichMediaAttachment],
    rows: Option<&[Vec<Btn>]>,
) -> Option<i32> {
    bot_api::send_rich_message(
        &state.http,
        &state.config.bot_token,
        chat_id,
        reply,
        html.as_ref(),
        media,
        rows,
        false,
    )
    .await
}

pub async fn safe_edit_rich(
    state: &AppState,
    chat_id: i64,
    msg_id: i32,
    html: impl AsRef<str>,
    rows: Option<&[Vec<Btn>]>,
    wait_on_small: bool,
) -> Option<()> {
    bot_api::edit_rich_message(
        &state.http,
        &state.config.bot_token,
        chat_id,
        msg_id,
        html.as_ref(),
        &[],
        rows,
        wait_on_small,
    )
    .await
}

pub async fn safe_edit_rich_with_media(
    state: &AppState,
    chat_id: i64,
    msg_id: i32,
    html: impl AsRef<str>,
    media: &[RichMediaAttachment],
    rows: Option<&[Vec<Btn>]>,
    wait_on_small: bool,
) -> Option<()> {
    bot_api::edit_rich_message(
        &state.http,
        &state.config.bot_token,
        chat_id,
        msg_id,
        html.as_ref(),
        media,
        rows,
        wait_on_small,
    )
    .await
}

pub async fn safe_edit_markup(
    state: &AppState,
    chat_id: i64,
    msg_id: i32,
    rows: &[Vec<Btn>],
    wait_on_small: bool,
) {
    if let Err(e) = bot_api::edit_reply_markup(
        &state.http,
        &state.config.bot_token,
        chat_id,
        msg_id,
        rows,
        wait_on_small,
    )
    .await
    {
        warn!("editMessageReplyMarkup failed in {chat_id}/{msg_id}: {e}");
    }
}

pub async fn delete_chat_messages(client: &Client, chat_id: i64, msg_ids: &[i32]) {
    if msg_ids.is_empty() {
        return;
    }
    let res = tokio::time::timeout(Duration::from_secs(10), async {
        match classify_bot_chat_id(chat_id) {
            BotChatIdKind::Channel(channel_id) => {
                if let Ok(peer) = client.resolve(chat_id).await
                    && let Ok(tl::enums::InputPeer::Channel(ch)) =
                        client.resolve_to_input_peer(&peer).await
                {
                    let req = tl::functions::channels::DeleteMessages {
                        channel: tl::enums::InputChannel::InputChannel(tl::types::InputChannel {
                            channel_id,
                            access_hash: ch.access_hash,
                        }),
                        id: msg_ids.to_vec(),
                    };
                    let _ = client.invoke(&req).await;
                    return;
                }
                let _ = client.delete_messages(msg_ids, true).await;
            }
            _ => {
                let _ = client.delete_messages(msg_ids, true).await;
            }
        }
    })
    .await;
    if res.is_err() {
        warn!("delete_chat_messages timed out in {chat_id}");
    }
}

pub async fn answer_callback(
    state: &Arc<AppState>,
    query: &ferogram::update::CallbackQuery,
    text: Option<&str>,
    alert: bool,
) {
    state.mark_callback_answered(query.query_id).await;
    let mut ans = query.answer();
    if let Some(msg) = text {
        let clamped = bot_api::truncate_chars(msg.trim(), 195);
        if alert {
            ans = ans.alert(clamped);
        } else {
            ans = ans.text(clamped);
        }
    }
    let _ = tokio::time::timeout(Duration::from_secs(8), ans.send(&state.bot)).await;
}

pub async fn fetch_single_user(
    client: &Client,
    target: ferogram::PeerRef,
) -> Option<tl::types::User> {
    tokio::time::timeout(Duration::from_secs(8), async move {
        let peer = client.resolve(target).await.ok()?;
        let tl::enums::Peer::User(u) = peer else {
            return None;
        };
        let users = client.get_users_by_id(&[u.user_id]).await.ok()?;
        match users.into_iter().flatten().next()?.raw {
            tl::enums::User::User(usr) => Some(usr),
            tl::enums::User::Empty(_) => None,
        }
    })
    .await
    .ok()
    .flatten()
}

pub fn user_display_mention(u: &tl::types::User) -> String {
    let name = match (&u.first_name, &u.last_name) {
        (Some(f), Some(l)) if !l.is_empty() => format!("{f} {l}"),
        (Some(f), _) => f.clone(),
        _ => u.id.to_string(),
    };
    html_mention(u.id, &name)
}

pub async fn resolve_chat_peer_id(client: &Client, target: &str) -> Option<i64> {
    let trimmed = target.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(id) = trimmed.parse::<i64>() {
        return Some(id);
    }
    let handle = trimmed
        .trim_start_matches("https://t.me/")
        .trim_start_matches("http://t.me/")
        .trim_start_matches("t.me/");
    if handle.is_empty() || handle.starts_with('+') || handle.starts_with("joinchat/") {
        return None;
    }
    let peer = client.resolve(handle).await.ok()?;
    Some(peer_to_bot_id(&peer))
}

pub async fn resolve_helper_user(state: &AppState) -> anyhow::Result<tl::types::User> {
    if let Some(slot) = state.resolve_helper_slot(None).await {
        return Ok(slot.user);
    }
    if !state.config.helper_username.is_empty()
        && let Some(u) =
            fetch_single_user(&state.bot, state.config.helper_username.as_str().into()).await
    {
        return Ok(u);
    }
    let me = state
        .helper_user()
        .await
        .ok_or_else(|| anyhow::anyhow!("Assistant user not available"))?;
    if let Some(ref uname) = me.username
        && let Some(u) = fetch_single_user(&state.bot, uname.as_str().into()).await
    {
        return Ok(u);
    }
    Ok(me)
}

fn format_helper_ref(state: &AppState, helper: &tl::types::User) -> String {
    let uname = helper
        .username
        .as_deref()
        .filter(|s| !s.is_empty())
        .or_else(|| {
            (!state.config.helper_username.is_empty())
                .then_some(state.config.helper_username.as_str())
        });
    if let Some(u) = uname {
        if u.starts_with('@') {
            u.to_string()
        } else {
            format!("@{u}")
        }
    } else {
        helper.id.to_string()
    }
}

pub async fn ensure_assistant_peer_with(client: &Client, chat_id: i64) -> bool {
    if client.resolve(chat_id).await.is_ok() {
        return true;
    }
    if client.get_chat_full(chat_id).await.is_ok() && client.resolve(chat_id).await.is_ok() {
        return true;
    }
    let _ = client.warm_peer_cache_from_dialogs().await;
    if client.resolve(chat_id).await.is_ok() {
        return true;
    }
    warn!("Could not resolve peer {chat_id} on helper client");
    false
}

#[derive(Debug, Default)]
pub struct MemberRightsSummary {
    pub in_chat: bool,
    pub is_banned: bool,
    pub is_creator: bool,
    pub is_admin: bool,
    pub can_manage_chat: bool,
    pub can_delete_messages: bool,
    pub can_manage_video_chats: bool,
    pub can_invite_users: bool,
    pub can_promote_members: bool,
}

pub async fn inspect_channel_member(
    client: &Client,
    chat_id: i64,
    user_id: i64,
) -> Result<MemberRightsSummary, InvocationError> {
    match classify_bot_chat_id(chat_id) {
        BotChatIdKind::Channel(channel_id) => {
            let peer = client.resolve(chat_id).await?;
            let tl::enums::InputPeer::Channel(ch) = client.resolve_to_input_peer(&peer).await?
            else {
                return Ok(MemberRightsSummary::default());
            };
            let user_peer = client.resolve(user_id).await;
            let user_hash = match user_peer {
                Ok(_) => {
                    let up = client
                        .resolve_to_input_peer(&tl::enums::Peer::User(tl::types::PeerUser {
                            user_id,
                        }))
                        .await;
                    match up {
                        Ok(tl::enums::InputPeer::User(iu)) => iu.access_hash,
                        _ => 0,
                    }
                }
                Err(_) => 0,
            };
            let req = tl::functions::channels::GetParticipant {
                channel: tl::enums::InputChannel::InputChannel(tl::types::InputChannel {
                    channel_id,
                    access_hash: ch.access_hash,
                }),
                participant: tl::enums::InputPeer::User(tl::types::InputPeerUser {
                    user_id,
                    access_hash: user_hash,
                }),
            };
            let resp = client.invoke(&req).await?;
            let tl::enums::channels::ChannelParticipant::ChannelParticipant(cp) = resp;
            match cp.participant {
                tl::enums::ChannelParticipant::Creator(_) => Ok(MemberRightsSummary {
                    in_chat: true,
                    is_banned: false,
                    is_creator: true,
                    is_admin: true,
                    can_manage_chat: true,
                    can_delete_messages: true,
                    can_manage_video_chats: true,
                    can_invite_users: true,
                    can_promote_members: true,
                }),
                tl::enums::ChannelParticipant::Admin(a) => {
                    let tl::enums::ChatAdminRights::ChatAdminRights(r) = a.admin_rights;
                    Ok(MemberRightsSummary {
                        in_chat: true,
                        is_banned: false,
                        is_creator: false,
                        is_admin: true,
                        can_manage_chat: true,
                        can_delete_messages: r.delete_messages,
                        can_manage_video_chats: r.manage_call,
                        can_invite_users: r.invite_users,
                        can_promote_members: r.add_admins,
                    })
                }
                tl::enums::ChannelParticipant::Banned(_) => Ok(MemberRightsSummary {
                    in_chat: false,
                    is_banned: true,
                    ..Default::default()
                }),
                tl::enums::ChannelParticipant::Left(_) => Ok(MemberRightsSummary::default()),
                _ => Ok(MemberRightsSummary {
                    in_chat: true,
                    ..Default::default()
                }),
            }
        }
        BotChatIdKind::Chat(_) => {
            let participants = client.get_participants(chat_id, 0).await?;
            for p in participants {
                if p.user.id == user_id {
                    let is_creator = p.status == ferogram::participants::ParticipantStatus::Creator;
                    let is_admin =
                        is_creator || p.status == ferogram::participants::ParticipantStatus::Admin;
                    return Ok(MemberRightsSummary {
                        in_chat: true,
                        is_banned: p.status == ferogram::participants::ParticipantStatus::Banned,
                        is_creator,
                        is_admin,
                        can_manage_chat: is_admin,
                        can_delete_messages: is_admin,
                        can_manage_video_chats: is_admin,
                        can_invite_users: is_admin,
                        can_promote_members: is_creator,
                    });
                }
            }
            Ok(MemberRightsSummary::default())
        }
        BotChatIdKind::User(_) => Ok(MemberRightsSummary::default()),
    }
}

pub async fn get_chat_basic_info(
    client: &Client,
    chat_id: i64,
) -> Option<(String, Option<String>, i32)> {
    let full = client.get_chat_full(chat_id).await.ok()?;
    let tl::enums::messages::ChatFull::ChatFull(f) = full;
    let count = match &f.full_chat {
        tl::enums::ChatFull::ChannelFull(cf) => cf.participants_count.unwrap_or(0),
        tl::enums::ChatFull::ChatFull(cf) => match &cf.participants {
            tl::enums::ChatParticipants::ChatParticipants(p) => p.participants.len() as i32,
            _ => 0,
        },
        _ => 0,
    };
    for c in f.chats {
        match c {
            tl::enums::Chat::Channel(ch) => {
                return Some((ch.title, ch.username, count));
            }
            tl::enums::Chat::Chat(ch) => {
                return Some((ch.title, None, ch.participants_count.max(count)));
            }
            _ => {}
        }
    }
    None
}

pub async fn unban_helper_if_banned(
    client: &Client,
    chat_id: i64,
    helper_user_id: i64,
) -> (bool, Option<String>) {
    match client.restrict(chat_id, helper_user_id, |b| b).await {
        Ok(()) => {
            tokio::time::sleep(Duration::from_secs(1)).await;
            (true, None)
        }
        Err(e) => {
            let s = e.to_string().to_lowercase();
            if s.contains("chat_admin_required") || s.contains("right_forbidden") {
                (
                    false,
                    Some(format!(
                        "<h4>{} دسترسی محدود است</h4><p>اکانت دستیار در این گروه بن شده و ربات دسترسی آن بن (محدودکردن اعضا) ندارد؛ لطفا دستی از بن خارج کنید.</p>",
                        tag(emoji::LOCK)
                    )),
                )
            } else {
                (
                    false,
                    Some(format!(
                        "<h4>{} دستیار بن شده است</h4><p>اکانت دستیار توسط مدیر دیگری در این گروه بن شده است و امکان آن بن آن وجود ندارد.</p>",
                        tag(emoji::BAN)
                    )),
                )
            }
        }
    }
}

pub async fn promote_helper_member(
    client: &Client,
    chat_id: i64,
    helper_user_id: i64,
    full: bool,
) -> Result<(), InvocationError> {
    client
        .set_admin(chat_id, helper_user_id, |mut b| {
            b = b
                .delete_messages(true)
                .manage_call(true)
                .invite_users(true)
                .pin_messages(true);
            if full {
                b = b.ban_users(true).add_admins(true);
            }
            b
        })
        .await
}

pub async fn join_assistant_to_chat(
    state: &AppState,
    chat_id: i64,
    helper_user: &tl::types::User,
) -> (bool, Option<String>) {
    let Some(slot) = state.resolve_helper_slot(Some(helper_user.id)).await else {
        return (
            false,
            Some(format!(
                "<h4>{} خطای هلپر</h4><p>هیچ اکانت هلپر فعالی یافت نشد.</p>",
                tag(emoji::CLOSE)
            )),
        );
    };
    join_assistant_with(state, &slot, chat_id).await
}

pub async fn join_assistant_with(
    state: &AppState,
    slot: &HelperRuntime,
    chat_id: i64,
) -> (bool, Option<String>) {
    let helper_user = &slot.user;
    let helper_ref = format_helper_ref(state, helper_user);
    let public_username = get_chat_basic_info(&state.bot, chat_id)
        .await
        .and_then(|(_, u, _)| u);

    for attempt in 0..2 {
        let res: Result<(), InvocationError> = if let Some(ref uname) = public_username
            && attempt == 0
        {
            slot.client.join_chat(uname.as_str()).await
        } else {
            let link = match state
                .bot
                .export_invite_link(chat_id, None, None, false, None)
                .await
            {
                Ok(tl::enums::ExportedChatInvite::ChatInviteExported(inv)) => inv.link,
                Ok(tl::enums::ExportedChatInvite::ChatInvitePublicJoinRequests) => {
                    return (
                        false,
                        Some(format!(
                            "<h4>{} لینک دعوت نامعتبر است</h4><p>لینک دعوت گروه نامعتبر یا منقضی است؛ دسترسی دعوت ربات را بررسی کنید.</p>",
                            tag(emoji::LINK)
                        )),
                    );
                }
                Err(e) => {
                    return (
                        false,
                        Some(crate::format::friendly_error(
                            &e.to_string(),
                            "ساخت لینک دعوت",
                        )),
                    );
                }
            };
            slot.client.join_link(&link).await.map(|_| ())
        };

        match res {
            Ok(()) => {
                tokio::time::sleep(Duration::from_millis(1500)).await;
                return (true, None);
            }
            Err(ref e) if is_rpc_named(e, "USER_ALREADY_PARTICIPANT") => {
                return (true, None);
            }
            Err(ref e) if is_rpc_named(e, "INVITE_REQUEST_SENT") => {
                let _ = state.bot.join_request(chat_id, helper_user.id, true).await;
                tokio::time::sleep(Duration::from_secs(1)).await;
                return (true, None);
            }
            Err(ref e)
                if (is_rpc_named(e, "INVITE_HASH_EXPIRED")
                    || is_rpc_named(e, "INVITE_HASH_INVALID"))
                    && attempt == 0 =>
            {
                continue;
            }
            Err(ref e)
                if is_rpc_named(e, "INVITE_HASH_EXPIRED")
                    || is_rpc_named(e, "INVITE_HASH_INVALID") =>
            {
                return (
                    false,
                    Some(format!(
                        "<h4>{} لینک دعوت نامعتبر است</h4><p>لینک دعوت گروه نامعتبر یا منقضی است؛ دسترسی دعوت ربات را بررسی کنید.</p>",
                        tag(emoji::LINK)
                    )),
                );
            }
            Err(ref e) => {
                if let Some(wait_s) = flood_wait_secs(e) {
                    if attempt == 0 && wait_s > 0 && wait_s <= 12 {
                        tokio::time::sleep(Duration::from_secs(wait_s + 1)).await;
                        continue;
                    }
                    return (
                        false,
                        Some(format!(
                            "<h4>{} محدودیت موقت تلگرام</h4><p>تلگرام موقتا عضویت خودکار دستیار را محدود کرده است؛ لطفا {wait_s} ثانیه دیگر دوباره تلاش کنید یا اکانت دستیار ({helper_ref}) را دستی به گروه اضافه کنید.</p>",
                            tag(emoji::TIMER)
                        )),
                    );
                }
                let s = e.to_string();
                let low = s.to_lowercase();
                if low.contains("user_banned_in_channel") || low.contains("channel_banned") {
                    if attempt == 0 {
                        let (unbanned, uerr) =
                            unban_helper_if_banned(&state.bot, chat_id, helper_user.id).await;
                        if !unbanned {
                            return (false, uerr);
                        }
                        continue;
                    }
                    return (
                        false,
                        Some(format!(
                            "<h4>{} دستیار بن شده است</h4><p>اکانت دستیار توسط مدیر دیگری در این گروه بن شده است!</p>",
                            tag(emoji::BAN)
                        )),
                    );
                }
                if low.contains("frozen")
                    || low.contains("user_restricted")
                    || low.contains("peer_flood")
                {
                    let _ = state
                        .db
                        .set_helper_last_error(helper_user.id, Some(&s))
                        .await;
                    return (
                        false,
                        Some(format!(
                            "<h4>{} محدودیت اکانت دستیار</h4><p>اکانت دستیار ({helper_ref}) فعلا محدودیت عضویت از سمت تلگرام دارد؛ لطفا دستی آن را به گروه اضافه کنید.</p>",
                            tag(emoji::WARN)
                        )),
                    );
                }
                if low.contains("channels_too_much") {
                    let _ = state
                        .db
                        .set_helper_last_error(helper_user.id, Some("CHANNELS_TOO_MUCH"))
                        .await;
                    return (
                        false,
                        Some(format!(
                            "<h4>{} سقف عضویت اکانت دستیار</h4><p>تعداد گروه ها و کانال های اکانت دستیار به سقف مجاز تلگرام رسیده است.</p>",
                            tag(emoji::WARN)
                        )),
                    );
                }
                return (
                    false,
                    Some(crate::format::friendly_error(&s, "عضویت هلپر در گروه")),
                );
            }
        }
    }

    (
        false,
        Some(format!(
            "<h4>{} خطای افزودن هلپر</h4><p>افزودن هلپر به گروه انجام نشد؛ لطفا دوباره تلاش کنید.</p>",
            tag(emoji::CLOSE)
        )),
    )
}

pub async fn ensure_helper_ready(
    state: &AppState,
    chat_id: i64,
    auto_join: bool,
) -> (bool, Option<String>, bool) {
    let Some(first_slot) = state.resolve_helper_for_chat(chat_id).await else {
        return (
            false,
            Some(format!(
                "<h4>{} خطای هلپر</h4><p>هیچ اکانت هلپر فعالی متصل نیست؛ از پنل مالک یک هلپر اضافه کنید.</p>",
                tag(emoji::CLOSE)
            )),
            true,
        );
    };

    let first_res = ensure_helper_ready_with(state, &first_slot, chat_id, auto_join).await;
    if first_res.0 || !auto_join {
        return first_res;
    }

    if state.db.is_helper_failover_active().await.unwrap_or(true) {
        let mut tried = vec![first_slot.user_id];
        while let Some(alt_slot) = state.find_failover_helper(&tried).await {
            tried.push(alt_slot.user_id);
            let res = ensure_helper_ready_with(state, &alt_slot, chat_id, true).await;
            if res.0 {
                let _ = state
                    .db
                    .set_group_preferred_helper(chat_id, Some(alt_slot.user_id))
                    .await;
                info!(
                    chat_id,
                    from_helper = first_slot.user_id,
                    to_helper = alt_slot.user_id,
                    "Auto-failed over chat to healthy backup helper"
                );
                return (true, None, false);
            }
        }
    }

    first_res
}

pub async fn ensure_helper_ready_with(
    state: &AppState,
    slot: &HelperRuntime,
    chat_id: i64,
    auto_join: bool,
) -> (bool, Option<String>, bool) {
    let helper_user = &slot.user;

    let mut in_chat = false;
    let mut is_banned = false;
    let mut need_promote = false;

    match inspect_channel_member(&state.bot, chat_id, helper_user.id).await {
        Ok(mem) => {
            if mem.is_banned {
                is_banned = true;
            } else if mem.in_chat {
                in_chat = true;
                if !mem.is_admin || !mem.can_manage_video_chats {
                    need_promote = true;
                }
            }
        }
        Err(e) => {
            if !is_rpc_named(&e, "USER_NOT_PARTICIPANT") {
                warn!("inspect_channel_member for helper in {chat_id}: {e}");
            }
        }
    }

    if is_banned && auto_join {
        let (unbanned, unban_err) =
            unban_helper_if_banned(&state.bot, chat_id, helper_user.id).await;
        if !unbanned {
            return (false, unban_err, true);
        }
    } else if is_banned {
        return (
            false,
            Some(format!(
                "<h4>{} دستیار بن شده است</h4><p>ربات دستیار در این گروه بن شده است!</p>",
                tag(emoji::BAN)
            )),
            true,
        );
    }

    let bot_id = state.bot_user().await.map(|u| u.id).unwrap_or(0);

    if !in_chat {
        if !auto_join {
            return (
                false,
                Some(format!(
                    "<h4>{} نیاز به حضور هلپر</h4><p>ربات هلپر در گروه عضو نیست؛ ابتدا دکمه «افزودن هلپر» را بزنید.</p>",
                    tag(emoji::BOT)
                )),
                true,
            );
        }
        let me_rights = inspect_channel_member(&state.bot, chat_id, bot_id)
            .await
            .unwrap_or_default();
        if !(me_rights.is_admin && me_rights.can_invite_users) {
            return (
                false,
                Some(format!(
                    "<h4>{} نیاز به دسترسی دعوت</h4><p>ربات هلپر در گروه عضو نیست و ربات اصلی هم دسترسی دعوت ندارد؛ دکمه زیر را بزنید یا دسترسی ادمین بدهید.</p>",
                    tag(emoji::BOT)
                )),
                true,
            );
        }
        let (joined, join_err) = join_assistant_with(state, slot, chat_id).await;
        if !joined {
            return (false, join_err, true);
        }
        if me_rights.can_promote_members {
            let _ = promote_helper_member(&state.bot, chat_id, helper_user.id, false).await;
        }
    } else if need_promote && auto_join {
        let me_rights = inspect_channel_member(&state.bot, chat_id, bot_id)
            .await
            .unwrap_or_default();
        if me_rights.is_admin && me_rights.can_promote_members {
            let _ = promote_helper_member(&state.bot, chat_id, helper_user.id, false).await;
        }
    }

    if !ensure_assistant_peer_with(&slot.client, chat_id).await {
        return (
            false,
            Some(format!(
                "<h4>{} دسترسی دستیار ناقص است</h4><p>ربات دستیار هنوز به چت گروه دسترسی کامل ندارد (مطمئن شوید دستیار در گروه عضو و پیام ارسال برایش باز است).</p>",
                tag(emoji::BOT)
            )),
            true,
        );
    }

    (true, None, false)
}

pub async fn resolve_active_group_call(
    client: &Client,
    chat_id: i64,
) -> Result<Option<tl::enums::InputGroupCall>, String> {
    let full = client
        .get_chat_full(chat_id)
        .await
        .map_err(|e| e.to_string())?;
    let tl::enums::messages::ChatFull::ChatFull(f) = full;
    let call = match f.full_chat {
        tl::enums::ChatFull::ChannelFull(cf) => cf.call,
        tl::enums::ChatFull::ChatFull(cf) => cf.call,
        tl::enums::ChatFull::CommunityFull(_) => None,
    };
    Ok(call)
}

pub async fn ensure_active_group_call(client: &Client, chat_id: i64) -> Result<(), String> {
    match resolve_active_group_call(client, chat_id).await? {
        Some(_) => Ok(()),
        None => Err(String::from("NoActiveGroupCall")),
    }
}

pub async fn close_telegram_group_call(state: &AppState, chat_id: i64) -> Result<bool, String> {
    let slot = state.resolve_helper_for_chat(chat_id).await;
    let client = slot
        .as_ref()
        .map(|s| &s.client)
        .unwrap_or(&state.assistant);
    let calls = slot
        .as_ref()
        .map(|s| &s.calls)
        .unwrap_or(&state.calls);

    let Some(input_call) = resolve_active_group_call(client, chat_id).await? else {
        return Ok(false);
    };

    if let Err(e) = client
        .invoke(&tl::functions::phone::DiscardGroupCall { call: input_call })
        .await
    {
        let low = e.to_string().to_lowercase();
        if low.contains("groupcall_already_discarded") || low.contains("groupcall_invalid") {
            return Ok(false);
        }
        return Err(e.to_string());
    }

    let _ = calls.leave(chat_id).await;
    Ok(true)
}

pub async fn play_with_retry_at_profile(
    state: &AppState,
    chat_id: i64,
    media_path: &str,
    start_offset: Duration,
    require_existing_call: bool,
    video_profile: Option<tgcalls::VideoProfile>,
) -> Result<(), String> {
    let slot = state.resolve_helper_for_chat(chat_id).await;
    let client = slot
        .as_ref()
        .map(|s| &s.client)
        .unwrap_or(&state.assistant);
    let calls = slot
        .as_ref()
        .map(|s| &s.calls)
        .unwrap_or(&state.calls);

    if require_existing_call {
        ensure_active_group_call(client, chat_id).await?;
        state.call_tokens.write().await.remove(&chat_id);
    }

    let transient = [
        "groupcall_add_participants_failed",
        "telegramservererror",
        "interdc_",
        "rpc 500",
        "cannot be initialized more than once",
        "worker thread is gone",
        "-503",
    ];

    for attempt in 0..2 {
        let res = match (start_offset.is_zero(), video_profile) {
            (true, Some(prof)) => calls.play_with_profile(chat_id, media_path, prof).await,
            (true, None) => calls.play(chat_id, media_path).await,
            (false, Some(prof)) => {
                calls
                    .seek_with_profile(chat_id, media_path, start_offset, prof)
                    .await
            }
            (false, None) => calls.seek(chat_id, media_path, start_offset).await,
        };
        match res {
            Ok(()) => return Ok(()),
            Err(e) => {
                let msg = e.to_string();
                let low = msg.to_lowercase();
                if !calls.is_joined(chat_id).await
                    || low.contains("cannot be initialized more than once")
                    || low.contains("worker thread is gone")
                    || low.contains("connection")
                {
                    let _ = calls.leave(chat_id).await;
                }
                if attempt == 0 && transient.iter().any(|k| low.contains(k)) {
                    warn!(
                        "Retrying calls.play for chat {chat_id} (attempt 1/2) after transient error: {msg}"
                    );
                    tokio::time::sleep(Duration::from_secs(2)).await;
                    continue;
                }
                warn!("calls.play failed for chat {chat_id} without further retry: {msg}");
                return Err(msg);
            }
        }
    }

    Err(String::from("play_with_retry exhausted"))
}

pub async fn load_global_cover_media(state: &AppState) -> (Vec<RichMediaAttachment>, Option<&'static str>) {
    let mut attachments: Vec<RichMediaAttachment> = Vec::new();
    let mut cover_tag: Option<&'static str> = None;

    if let Ok(Some(c)) = state.db.get_global_cover().await {
        if let Some(ref lp) = c.local_path
            && Path::new(lp).is_file()
            && let Ok(bytes) = tokio::fs::read(lp).await
        {
            if c.media_type == "animation" {
                let ext = Path::new(lp)
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("mp4");
                attachments.push(RichMediaAttachment::media_bytes(
                    "cover",
                    "animation",
                    format!("cover.{ext}"),
                    if ext == "gif" {
                        "image/gif"
                    } else {
                        "video/mp4"
                    },
                    bytes,
                ));
                cover_tag = Some("<video src=\"tg://video?id=cover\"></video>");
            } else {
                attachments.push(RichMediaAttachment::photo_bytes(
                    "cover",
                    "cover.jpg",
                    bytes,
                ));
                cover_tag = Some("<figure><img src=\"tg://photo?id=cover\"/></figure>");
            }
        } else if let Some(ref fid) = c.file_id {
            if c.media_type == "animation" {
                attachments.push(RichMediaAttachment {
                    id: String::from("cover"),
                    kind: "animation",
                    source: bot_api::RichMediaSource::FileIdOrUrl(fid.clone()),
                });
                cover_tag = Some("<video src=\"tg://video?id=cover\"></video>");
            } else {
                attachments.push(RichMediaAttachment::photo_ref("cover", fid.clone()));
                cover_tag = Some("<figure><img src=\"tg://photo?id=cover\"/></figure>");
            }
        }
    }
    (attachments, cover_tag)
}

#[allow(clippy::too_many_arguments)]
pub async fn send_player_panel(
    state: &AppState,
    chat_id: i64,
    reply: ReplyTarget,
    heading: &str,
    title: &str,
    source_label: &str,
    source_value: &str,
    requester_raw: &str,
    rows: &[Vec<Btn>],
) -> Option<i32> {
    let (attachments, cover_tag) = load_global_cover_media(state).await;
    let html = texts::player_card_html(
        heading,
        title,
        source_label,
        source_value,
        requester_raw,
        cover_tag,
    );
    safe_reply_rich_with_media(state, chat_id, reply, html, &attachments, Some(rows)).await
}

#[allow(clippy::too_many_arguments)]
pub async fn edit_player_panel_card(
    state: &AppState,
    chat_id: i64,
    msg_id: i32,
    heading: &str,
    title: &str,
    source_label: &str,
    source_value: &str,
    requester_raw: &str,
    rows: &[Vec<Btn>],
) -> Option<()> {
    let (attachments, cover_tag) = load_global_cover_media(state).await;
    let html = texts::player_card_html(
        heading,
        title,
        source_label,
        source_value,
        requester_raw,
        cover_tag,
    );
    safe_edit_rich_with_media(state, chat_id, msg_id, html, &attachments, Some(rows), true).await
}

pub async fn has_group_player_permission(
    state: &AppState,
    chat_id: i64,
    user_id: i64,
    allow_requester: bool,
) -> bool {
    if crate::handlers::owner::is_sudo(state, user_id).await {
        return true;
    }
    if allow_requester
        && state
            .current_playing
            .read()
            .await
            .get(&chat_id)
            .is_some_and(|p| p.requester_id == Some(user_id))
    {
        return true;
    }
    if let Ok(Some(g)) = state.db.get_group(chat_id).await
        && (g.player_admins.contains(&user_id) || g.player_vices.contains(&user_id))
    {
        return true;
    }
    tokio::time::timeout(
        Duration::from_secs(10),
        inspect_channel_member(&state.bot, chat_id, user_id),
    )
    .await
    .ok()
    .and_then(Result::ok)
    .is_some_and(|m| m.is_creator)
}

pub async fn check_join_status(
    state: &AppState,
    chat_id: Option<i64>,
    user_id: i64,
    reply: ReplyTarget,
    allow_group_admins: bool,
    admin_label: bool,
) -> bool {
    if crate::handlers::owner::is_sudo(state, user_id).await {
        return true;
    }
    if allow_group_admins
        && let Some(cid) = chat_id
        && has_group_player_permission(state, cid, user_id, false).await
    {
        return true;
    }

    let Ok(fsub) = state.db.get_fsub_settings().await else {
        return true;
    };
    if !fsub.is_active || fsub.channels.is_empty() {
        return true;
    }

    let mut not_joined = Vec::new();
    for ch in &fsub.channels {
        match tokio::time::timeout(
            Duration::from_secs(10),
            inspect_channel_member(&state.bot, ch.chat_id, user_id),
        )
        .await
        {
            Ok(Ok(mem)) if mem.in_chat && !mem.is_banned => {}
            _ => not_joined.push(ch),
        }
    }

    if not_joined.is_empty() {
        return true;
    }

    if let Some(cid) = chat_id {
        let mut rows: Vec<Vec<Btn>> = Vec::with_capacity(not_joined.len());
        let mut list_html = String::new();
        for ch in not_joined {
            list_html.push_str(&format!("<li>{}</li>", escape_html(&ch.title)));
            rows.push(vec![Btn::url_icon(
                emoji::CHANNEL,
                format!("عضویت در {}", ch.title),
                ch.link.clone(),
            )]);
        }
        let role_label = if admin_label {
            "مدیر گرامی"
        } else {
            "کاربر گرامی"
        };
        let lock = tag(emoji::LOCK);
        let prompt = format!(
            "<h4>{lock} نیاز به عضویت در کانال ها</h4><p><b>{role_label}</b>، برای استفاده از ربات ابتدا باید در کانال های زیر عضو شوید:</p><ul>{list_html}</ul>"
        );
        let _ = safe_reply_rich(state, cid, reply, prompt, Some(&rows)).await;
    }
    false
}

pub async fn save_cinema_bookmark_if_applicable(
    state: &AppState,
    chat_id: i64,
    pb: &PlaybackState,
) {
    let Some(ref meta) = pb.cinema_meta else {
        return;
    };
    if meta.is_trailer {
        return;
    }
    let elapsed = if pb.is_paused {
        pb.offset
    } else {
        pb.offset + (pb.started_at.elapsed().as_secs_f64() * pb.speed) as i64
    };
    let key = crate::cinema::bookmark_key_from_meta(meta);
    if pb.duration >= 180 && elapsed + 45 >= pb.duration {
        let _ = state.db.remove_group_cinema_bookmark(chat_id, &key).await;
        return;
    }
    if elapsed < 20 {
        return;
    }
    let bm = crate::db::CinemaBookmark {
        key,
        title: meta.title.clone(),
        episode_label: meta.episode_title.clone(),
        quality_label: meta.quality_label.clone(),
        position_sec: elapsed,
        duration_sec: pb.duration,
        updated_unix: now_unix_f64() as i64,
    };
    let _ = state.db.upsert_group_cinema_bookmark(chat_id, bm).await;
}

/// Result of stopping VC playback in a chat.
pub struct StopPlaybackOutcome {
    pub stopped: Option<PlaybackState>,
    pub had_call_token: bool,
    pub left_call: bool,
    pub leave_error: Option<String>,
}

/// Stops VC playback for `chat_id` without holding `current_playing` or `chat_lock` across slow I/O.
pub async fn stop_chat_playback(state: &Arc<AppState>, chat_id: i64) -> StopPlaybackOutcome {
    let lock = state.chat_lock(chat_id).await;
    let _guard = lock.lock().await;

    let had_call_token = { state.call_tokens.write().await.remove(&chat_id).is_some() };
    // Resolve the active helper's Calls manager before removing `current_playing`,
    // and never call `calls_for_chat` while holding any `current_playing` guard.
    let calls = state.calls_for_chat(chat_id).await;
    let stopped = { state.current_playing.write().await.remove(&chat_id) };

    let (left_call, leave_error) = match tokio::time::timeout(
        Duration::from_secs(15),
        calls.leave(chat_id),
    )
    .await
    {
        Ok(Ok(())) => (true, None),
        Ok(Err(tgcalls::TgCallsError::NotJoined)) => (false, None),
        Ok(Err(e)) => (false, Some(e.to_string())),
        Err(_) => (false, Some(String::from("call leave timed out after 15s"))),
    };

    if stopped.is_some() || had_call_token || left_call {
        let _ = tokio::time::timeout(
            Duration::from_secs(5),
            state.db.clear_group_queue(chat_id),
        )
        .await;
    }

    drop(_guard);

    if let Some(ref d) = stopped {
        d.release_video_permit();
        save_cinema_bookmark_if_applicable(state, chat_id, d).await;
        if !d.path.is_empty() && Path::new(&d.path).exists() {
            let _ = tokio::fs::remove_file(&d.path).await;
        }
    }

    StopPlaybackOutcome {
        stopped,
        had_call_token,
        left_call,
        leave_error,
    }
}

pub async fn advance_or_finish_track(
    state: &Arc<AppState>,
    chat_id: i64,
    expected_run_id: Option<u64>,
) -> bool {
    let lock = state.chat_lock(chat_id).await;
    let _guard = lock.lock().await;

    let data = {
        let map = state.current_playing.read().await;
        let Some(d) = map.get(&chat_id) else {
            return false;
        };
        if let Some(exp) = expected_run_id
            && d.run_id != exp
        {
            return false;
        }
        d.clone()
    };

    let mut queue_list = state
        .db
        .get_group(chat_id)
        .await
        .ok()
        .flatten()
        .map(|g| g.queue)
        .unwrap_or_default();

    let mut premature_cinema_failure = false;
    if data.cinema_meta.is_some() {
        let wall_elapsed = (now_unix_f64() - data.start_unix).max(0.0);
        let calls_chk = state.calls_for_chat(chat_id).await;
        let played_secs = calls_chk
            .progress(chat_id)
            .await
            .ok()
            .map(|p| {
                p.elapsed
                    .saturating_sub(Duration::from_secs(data.offset.max(0) as u64))
                    .as_secs()
            })
            .unwrap_or(0);
        let expected_remaining = if data.duration > 0 {
            (data.duration - data.offset).max(0)
        } else {
            9999
        };
        if expected_remaining >= 30 && wall_elapsed < 18.0 && played_secs < 6 {
            premature_cinema_failure = true;
            warn!(
                chat_id,
                title = %data.title,
                wall_elapsed,
                played_secs,
                "Cinema stream ended prematurely; aborting auto-next cascade"
            );
        }
    }

    if data.is_looping && queue_list.is_empty() && !premature_cinema_failure {
        {
            let mut map = state.current_playing.write().await;
            if let Some(entry) = map.get_mut(&chat_id) {
                entry.suppress_end_until = now_unix_f64() + 2.0;
            }
        }
        if let Some(ref meta) = data.cinema_meta
        && !meta.is_trailer
    {
        let key = crate::cinema::bookmark_key_from_meta(meta);
        let _ = state.db.remove_group_cinema_bookmark(chat_id, &key).await;
        if crate::handlers::cinema::try_auto_next_episode_locked(
            state,
            chat_id,
            meta,
            data.helper_id,
            data.requester_id,
            &data.panel_requester_html,
        )
        .await
        {
            return true;
        }
    }

    let calls = state.calls_for_chat(chat_id).await;
        let loop_profile = if data.has_video {
            state.config.default_video_profile()
        } else {
            tgcalls::VideoProfile::audio_only()
        };
        if let Err(e) = calls.play_with_profile(chat_id, &data.path, loop_profile).await {
            error!("Loop replay error in {chat_id}: {e}");
            return false;
        }
        {
            let mut map = state.current_playing.write().await;
            if let Some(entry) = map.get_mut(&chat_id) {
                entry.started_at = Instant::now();
                entry.start_unix = now_unix_f64();
                entry.offset = 0;
                entry.is_paused = false;
            }
        }
        return false;
    }

    if premature_cinema_failure && queue_list.is_empty() {
        let calls = state.calls_for_chat(chat_id).await;
        let _ = tokio::time::timeout(Duration::from_secs(15), calls.leave(chat_id)).await;
        {
            if let Some(rm) = state.current_playing.write().await.remove(&chat_id) {
                rm.release_video_permit();
            }
            data.release_video_permit();
        }
        drop(_guard);
        if let Some(msg_id) = data.panel_msg_id {
            delete_chat_messages(&state.bot, chat_id, &[msg_id]).await;
        }
        let warn_html = format!(
            "<h4>{} قطع استریم سینما</h4><p>دریافت و پخش <b>{}</b> از سرور فایل در لحظه اتصال قطع شد یا در دسترس نبود. لطفاً کیفیت یا لینک دیگری را انتخاب کنید.</p>",
            tag(emoji::WARN),
            escape_html(&data.title),
        );
        safe_send_rich(state, chat_id, warn_html, None).await;
        return true;
    }

    if !queue_list.is_empty() {
        let next_track = queue_list.remove(0);
        let next_playable = if next_track.cinema_meta.is_some() {
            crate::cinema::prepare_cinema_playback_url(state, &next_track.path, None).await
        } else {
            next_track.path.clone()
        };
        let (effective_video, next_permit, next_profile) = acquire_or_reuse_video_permit(
            state,
            data.video_permit.clone(),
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
            if let Some(p) = next_permit {
                p.release();
            }
            error!("Failed to advance to next queue item in {chat_id}: {e}");
            if !premature_cinema_failure
                && let Some(ref meta) = data.cinema_meta
                && !meta.is_trailer
            {
                let key = crate::cinema::bookmark_key_from_meta(meta);
                let _ = state.db.remove_group_cinema_bookmark(chat_id, &key).await;
                if crate::handlers::cinema::try_auto_next_episode_locked(
                    state,
                    chat_id,
                    meta,
                    data.helper_id,
                    data.requester_id,
                    &data.panel_requester_html,
                )
                .await
                {
                    drop(_guard);
                    if let Some(msg_id) = data.panel_msg_id {
                        delete_chat_messages(&state.bot, chat_id, &[msg_id]).await;
                    }
                    return true;
                }
            }

            let calls = state.calls_for_chat(chat_id).await;
            let _ = tokio::time::timeout(Duration::from_secs(15), calls.leave(chat_id)).await;
            {
                if let Some(rm) = state.current_playing.write().await.remove(&chat_id) {
                    rm.release_video_permit();
                }
                data.release_video_permit();
            }
            drop(_guard);
            if let Some(msg_id) = data.panel_msg_id {
                delete_chat_messages(&state.bot, chat_id, &[msg_id]).await;
            }
            return true;
        }

        let _ = state.db.set_group_queue(chat_id, &queue_list).await;
        if !data.path.is_empty() && data.path != next_playable && Path::new(&data.path).exists() {
            let _ = tokio::fs::remove_file(&data.path).await;
        }

        let new_run_id = next_run_id();
        let req_mention = next_track
            .requester_name
            .clone()
            .unwrap_or_else(|| String::from("کاربر"));
        let active_hid = if data.helper_id != 0 {
            data.helper_id
        } else {
            state.helper_user().await.map(|u| u.id).unwrap_or(0)
        };
        let heading = String::from("موزیک در حال پخش میباشد (از صف)");

        if !premature_cinema_failure
            && let Some(ref meta) = data.cinema_meta
            && !meta.is_trailer
        {
            let key = crate::cinema::bookmark_key_from_meta(meta);
            let _ = state.db.remove_group_cinema_bookmark(chat_id, &key).await;
        }

        let new_state = PlaybackState {
            path: next_playable,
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
            state
                .current_playing
                .write()
                .await
                .insert(chat_id, new_state);
        }
        drop(_guard);

        if let Some(msg_id) = data.panel_msg_id {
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
        let panel_msg_id = send_player_panel(
            state,
            chat_id,
            ReplyTarget::default(),
            &heading,
            &next_track.title,
            "پلتفرم",
            &next_track.track_type,
            &req_mention,
            &rows,
        )
        .await;
        if let Some(pid) = panel_msg_id {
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

    if let Some(ref meta) = data.cinema_meta
        && !meta.is_trailer
    {
        let key = crate::cinema::bookmark_key_from_meta(meta);
        let _ = state.db.remove_group_cinema_bookmark(chat_id, &key).await;
        if crate::handlers::cinema::try_auto_next_episode_locked(
            state,
            chat_id,
            meta,
            data.helper_id,
            data.requester_id,
            &data.panel_requester_html,
        )
        .await
        {
            drop(_guard);
            if let Some(msg_id) = data.panel_msg_id {
                delete_chat_messages(&state.bot, chat_id, &[msg_id]).await;
            }
            return true;
        }
    }

    let calls = state.calls_for_chat(chat_id).await;
    let _ = tokio::time::timeout(Duration::from_secs(15), calls.leave(chat_id)).await;
    {
        state
            .replay_cache
            .write()
            .await
            .insert(chat_id, data.clone_for_replay());
    }
    {
        if let Some(rm) = state.current_playing.write().await.remove(&chat_id) {
            rm.release_video_permit();
        }
        data.release_video_permit();
    }
    drop(_guard);

    if let Some(msg_id) = data.panel_msg_id {
        delete_chat_messages(&state.bot, chat_id, &[msg_id]).await;
    }
    if !data.path.is_empty() && Path::new(&data.path).exists() {
        let _ = tokio::fs::remove_file(&data.path).await;
    }

    let duration_str = format_duration(data.duration);
    let finish_html = texts::track_finished_html(&data.title, &data.size_str, &duration_str);
    safe_send_rich(state, chat_id, finish_html, Some(&replay_rows(chat_id))).await;
    true
}

pub fn spawn_panel_progress_updater(state: Arc<AppState>, chat_id: i64, run_id: u64) {
    tokio::spawn(async move {
        let mut last_markup_edit = 0.0_f64;
        let mut edit_cooldown_until = 0.0_f64;
        let mut first_tick = true;

        loop {
            let sleep_secs = if first_tick {
                first_tick = false;
                5
            } else {
                10
            };
            tokio::time::sleep(Duration::from_secs(sleep_secs)).await;

            let snap = {
                let map = state.current_playing.read().await;
                match map.get(&chat_id) {
                    Some(d) if d.run_id == run_id => d.clone(),
                    _ => break,
                }
            };

            if snap.started_at.elapsed() >= Duration::from_secs(6)
                && now_unix_f64() >= snap.suppress_end_until
            {
                let calls = state.calls_for_chat(chat_id).await;
                if !calls.is_joined(chat_id).await {
                    tracing::warn!(
                        "progress_updater: call no longer joined for chat={} run_id={}; cleaning up stale panel",
                        chat_id,
                        run_id
                    );
                    let finished = advance_or_finish_track(&state, chat_id, Some(run_id)).await;
                    if finished {
                        break;
                    }
                    continue;
                }
            }

            let elapsed = if snap.is_paused {
                snap.offset as f64
            } else {
                snap.started_at.elapsed().as_secs_f64() * snap.speed + snap.offset as f64
            };

            if snap.duration > 0 && elapsed >= (snap.duration as f64 + 2.0) && !snap.is_paused {
                let finished = advance_or_finish_track(&state, chat_id, Some(run_id)).await;
                if finished {
                    break;
                }
                continue;
            }

            if snap.panel_collapsed || snap.is_paused {
                continue;
            }

            if snap.panel_msg_id.is_none() {
                continue;
            }

            let now = now_unix_f64();
            if now < edit_cooldown_until || (now - last_markup_edit) < 4.0 {
                continue;
            }

            let queue_len = state
                .db
                .get_group(chat_id)
                .await
                .ok()
                .flatten()
                .map(|g| g.queue.len())
                .unwrap_or(0);

            // Re-read PlaybackState after DB I/O so we never overwrite a freshly clicked
            // button state (pause/mute/volume/loop/seek) with a stale pre-DB snapshot.
            let fresh = {
                let map = state.current_playing.read().await;
                match map.get(&chat_id) {
                    Some(d) if d.run_id == run_id => d.clone(),
                    _ => break,
                }
            };
            if fresh.panel_collapsed || fresh.is_paused {
                continue;
            }
            let Some(msg_id) = fresh.panel_msg_id else {
                continue;
            };
            let fresh_elapsed =
                fresh.started_at.elapsed().as_secs_f64() * fresh.speed + fresh.offset as f64;

            let rows = player_rows(
                chat_id,
                fresh.duration,
                fresh_elapsed.max(0.0) as i64,
                fresh.is_muted,
                fresh.volume,
                fresh.is_paused,
                fresh.is_looping,
                queue_len,
                fresh.duration >= 3600,
            );
            last_markup_edit = now;
            if let Err(err) = bot_api::edit_reply_markup(
                &state.http,
                &state.config.bot_token,
                chat_id,
                msg_id,
                &rows,
                false,
            )
            .await
            {
                match err {
                    BotApiError::RateLimited(wait_s) => {
                        edit_cooldown_until = now_unix_f64() + (wait_s + 1).min(60) as f64;
                    }
                    ref other => {
                        let msg = other.to_string();
                        let low = msg.to_ascii_lowercase();
                        if !low.contains("message is not modified") {
                            warn!(
                                "panel progress edit_reply_markup failed in {chat_id}/{msg_id}: {msg}"
                            );
                        }
                        if low.contains("message to edit not found")
                            || low.contains("message can't be edited")
                            || low.contains("message_id_invalid")
                        {
                            break;
                        }
                    }
                }
            }
        }
    });
}

pub async fn load_thumb_bytes(state: &AppState, image_url: Option<&str>) -> Option<Vec<u8>> {
    if let Some(u) = image_url
        && let Some(bytes) = media::download_image(&state.http, u).await
    {
        return Some(bytes);
    }
    let fallback_path = state.config.assets_dir.join("fallback_thumb.jpg");
    if fallback_path.is_file()
        && let Ok(bytes) = tokio::fs::read(&fallback_path).await
        && !bytes.is_empty()
    {
        return Some(bytes);
    }
    None
}

#[allow(clippy::too_many_arguments)]
pub async fn send_search_photo_panel(
    state: &AppState,
    chat_id: i64,
    reply: ReplyTarget,
    image_url: Option<&str>,
    source_label: &str,
    title: &str,
    artist_label: Option<&str>,
    artist: &str,
    duration_str: Option<&str>,
    index_one_based: usize,
    total: usize,
    rows: &[Vec<Btn>],
) -> Option<i32> {
    let thumb = load_thumb_bytes(state, image_url).await;
    let html = texts::search_card_html(
        source_label,
        title,
        artist_label,
        artist,
        duration_str,
        index_one_based,
        total,
        thumb.is_some(),
    );
    let media = thumb
        .map(|b| vec![RichMediaAttachment::photo_bytes("thumb", "thumb.jpg", b)])
        .unwrap_or_default();
    safe_reply_rich_with_media(state, chat_id, reply, html, &media, Some(rows)).await
}

pub async fn sync_installed_groups_helpers(state: Arc<AppState>) {
    let mut synced = HashSet::new();
    for slot in state.list_helper_runtimes().await {
        let mut dialog_count = 0usize;
        let mut iter = slot.client.iter_dialogs();
        while let Ok(Some(d)) = iter.next(&slot.client).await {
            dialog_count += 1;
            if let Some(chat_id) = d.peer().map(peer_to_bot_id) {
                let kind = classify_bot_chat_id(chat_id);
                let is_group_or_channel = !matches!(kind, BotChatIdKind::User(_));
                if is_group_or_channel && state.db.is_group_installed(chat_id).await {
                    let _ = ensure_helper_ready(&state, chat_id, true).await;
                    synced.insert(chat_id);
                }
            }
            if dialog_count >= 80 {
                break;
            }
        }
    }

    if let Ok(ids) = state.db.list_group_ids().await {
        for gid in ids {
            if !synced.contains(&gid) {
                let _ = ensure_helper_ready(&state, gid, true).await;
            }
        }
    }
    info!(count = synced.len(), "Synced installed group helpers");
}

pub async fn monitor_voice_activity(state: Arc<AppState>) {
    loop {
        tokio::time::sleep(Duration::from_secs(5)).await;
        let active_chats: Vec<i64> = state.current_playing.read().await.keys().copied().collect();
        let helper_ids: HashSet<i64> = {
            let mut ids: HashSet<i64> = state.helpers.read().await.keys().copied().collect();
            if let Some(u) = state.helper_user().await {
                ids.insert(u.id);
            }
            ids
        };
        for chat_id in active_chats {
            let calls = state.calls_for_chat(chat_id).await;
            if let Ok(participants) = calls.get_participants(chat_id).await {
                let mut uids = Vec::new();
                for p in participants {
                    let uid = match p.peer {
                        tl::enums::Peer::User(u) => u.user_id,
                        _ => continue,
                    };
                    if helper_ids.contains(&uid) {
                        continue;
                    }
                    uids.push(uid);
                }
                let _ = state.db.inc_voice_stats(chat_id, &uids).await;
            }
        }
    }
}

pub fn acquire_or_reuse_video_permit(
    state: &AppState,
    prev_permit: Option<Arc<VideoPermitSlot>>,
    wants_video: bool,
) -> (bool, Option<Arc<VideoPermitSlot>>, tgcalls::VideoProfile) {
    if !wants_video {
        if let Some(p) = prev_permit {
            p.release();
        }
        return (false, None, tgcalls::VideoProfile::audio_only());
    }
    if let Some(p) = prev_permit {
        return (true, Some(p), state.config.default_video_profile());
    }
    if let Some(p) = state.try_acquire_video_permit() {
        return (true, Some(p), state.config.default_video_profile());
    }
    (false, None, tgcalls::VideoProfile::audio_only())
}

pub fn next_run_id() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(1);
    COUNTER.fetch_add(1, Ordering::Relaxed)
}
