use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use ferogram::{
    InputMessage,
    update::{CallbackQuery, IncomingMessage},
};
use regex::Regex;

use crate::bot_api::{ReplyTarget, RichMediaAttachment, truncate_chars};
use crate::cinema::{
    self, CinemaDetail, CinemaEpisode, CinemaGenre, CinemaSearchCache, CinemaSourceLink,
    CinemaStreamRequest, CinemaSummary,
};
use crate::db::{CinemaCacheEntry, CinemaPlaybackMeta, GroupDoc, QueueItem};
use crate::emoji::{self, tag};
use crate::format::{escape_html, format_hhmmss, friendly_error, peer_to_bot_id};
use crate::handlers::controls;
use crate::markups::{Btn, add_helper_rows, player_rows};
use crate::media_delivery::{
    TempFilesCleanup, copy_cached_telegram_message, probe_video_geometry, remux_to_mp4_if_needed,
    send_media_to_archive_or_direct, upload_optional_thumb,
};
use crate::state::{AppState, PlaybackState, now_unix_f64};
use crate::telegram_helpers::{
    acquire_or_reuse_video_permit, answer_callback, check_join_status, delete_chat_messages,
    ensure_active_group_call, ensure_helper_ready, has_group_player_permission, load_thumb_bytes,
    next_run_id, play_with_retry_at_profile, safe_edit_rich, safe_edit_rich_with_media,
    safe_reply_rich, safe_reply_rich_with_media, safe_send_rich, send_player_panel,
    spawn_panel_progress_updater, user_mention_for,
};
use crate::texts;

static CINEMA_MOVIE_CMD_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:[/!]?(?:movie|film|cinema)(?:@\w+)?|فیلم|سینما)(?:\s+(.*))?$")
        .expect("cinema movie command regex")
});
static CINEMA_SERIE_CMD_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:[/!]?(?:serie|series)(?:@\w+)?|سریال)(?:\s+(.*))?$")
        .expect("cinema serie command regex")
});
static CINEMA_SETTINGS_CMD_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:تنظیمات سینما|دسترسی سینما|cinema\s*settings?)$")
        .expect("cinema settings command regex")
});
static CINEMA_BOOKMARKS_CMD_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:ادامه تماشا|بوکمارک سینما|نشان شده های سینما|cinema\s*bookmarks?)$")
        .expect("cinema bookmarks command regex")
});

const EPISODES_PER_PAGE: usize = 8;
const GENRES_PER_PAGE: usize = 12;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CommandKind {
    MovieOrAll,
    SerieOnly,
}

fn parse_cinema_search_command(text: &str) -> Option<(CommandKind, String)> {
    let trimmed = text.trim();
    if let Some(caps) = CINEMA_SERIE_CMD_RE.captures(trimmed) {
        let q = caps.get(1).map(|m| m.as_str().trim()).unwrap_or("");
        return Some((CommandKind::SerieOnly, q.to_string()));
    }
    if let Some(caps) = CINEMA_MOVIE_CMD_RE.captures(trimmed) {
        let q = caps.get(1).map(|m| m.as_str().trim()).unwrap_or("");
        return Some((CommandKind::MovieOrAll, q.to_string()));
    }
    None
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

    if CINEMA_SETTINGS_CMD_RE.is_match(text) {
        if !msg.is_any_group() {
            safe_reply_rich(
                state,
                chat_id,
                reply,
                format!(
                    "<h4>{} تنظیمات سینما</h4><p>تنظیمات دسترسی سینما برای هر گروه جداگانه داخل همان گروه انجام می شود.</p>",
                    tag(emoji::GEAR)
                ),
                None,
            )
            .await;
            return true;
        }
        if !state.db.is_group_installed(chat_id).await {
            return false;
        }
        if !has_group_player_permission(state, chat_id, user_id, false).await {
            safe_reply_rich(
                state,
                chat_id,
                reply,
                format!(
                    "<h4>{} عدم دسترسی</h4><p>فقط مالک گروه، معاونین و مدیران پلیر می توانند تنظیمات دسترسی سینما را تغییر دهند.</p>",
                    tag(emoji::BAN)
                ),
                None,
            )
            .await;
            return true;
        }
        let group = state.db.get_group(chat_id).await.ok().flatten().unwrap_or_default();
        let (html, rows) = build_group_settings_card(&group);
        safe_reply_rich(state, chat_id, reply, html, Some(&rows)).await;
        return true;
    }

    if CINEMA_BOOKMARKS_CMD_RE.is_match(text) {
        if !msg.is_any_group() || !state.db.is_group_installed(chat_id).await {
            return false;
        }
        if !ensure_cinema_entry_allowed(state, Some(chat_id), user_id, reply).await {
            return true;
        }
        let group = state.db.get_group(chat_id).await.ok().flatten().unwrap_or_default();
        let is_admin = has_group_player_permission(state, chat_id, user_id, false).await;
        let (html, rows) = build_bookmarks_card(&group, user_id, is_admin);
        safe_reply_rich(state, chat_id, reply, html, Some(&rows)).await;
        return true;
    }

    let Some((kind, query_str)) = parse_cinema_search_command(text) else {
        return false;
    };

    if msg.is_any_group() && !state.db.is_group_installed(chat_id).await {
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

    let group_opt = if msg.is_any_group() {
        Some(chat_id)
    } else {
        None
    };

    if !ensure_cinema_entry_allowed(state, group_opt, user_id, reply).await {
        return true;
    }

    if query_str.is_empty() {
        let group = if let Some(cid) = group_opt {
            state.db.get_group(cid).await.ok().flatten().unwrap_or_default()
        } else {
            GroupDoc::default()
        };
        let (html, rows) = build_cinema_hub_card(user_id, group_opt.is_some(), &group);
        safe_reply_rich(state, chat_id, reply, html, Some(&rows)).await;
        return true;
    }

    let media_type = match kind {
        CommandKind::SerieOnly => Some("serie"),
        CommandKind::MovieOrAll => None,
    };
    let clean_query = if let Some(rest) = query_str.strip_prefix("https://") {
        rest.trim()
    } else {
        query_str.as_str()
    };
    if clean_query.chars().count() < 2 {
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!(
                "<h4>{} عبارت جستجو کوتاه است</h4><p>حداقل ۲ حرف از نام فیلم یا سریال را بنویسید، مثلا: <code>فیلم inception</code></p>",
                tag(emoji::WARN)
            ),
            None,
        )
        .await;
        return true;
    }

    let Some(wait_id) = safe_reply_rich(
        state,
        chat_id,
        reply,
        format!(
            "<h4>{} در حال جستجو در آرشیو سینما موورا…</h4><p>عبارت: <code>{}</code></p>",
            tag(emoji::SEARCH),
            escape_html(clean_query)
        ),
        None,
    )
    .await
    else {
        return true;
    };

    match cinema::search_cinema(state, clean_query, media_type, 10).await {
        Ok(items) if items.is_empty() => {
            delete_chat_messages(&state.bot, chat_id, &[wait_id]).await;
            safe_reply_rich(
                state,
                chat_id,
                reply,
                format!(
                    "<h4>{} نتیجه ای یافت نشد</h4><p>عنوان <code>{}</code> در آرشیو موورا پیدا نشد. نام انگلیسی یا بخشی از نام را هم امتحان کنید.</p>",
                    tag(emoji::CLOSE),
                    escape_html(clean_query)
                ),
                Some(&[vec![
                    Btn::cb_icon(emoji::VIDEO, "مرکز سینما", format!("cin:hub:{user_id}")),
                    Btn::cb_icon(emoji::CLOSE, "بستن", format!("cin:x:{user_id}")),
                ]]),
            )
            .await;
        }
        Ok(items) => {
            let sid = short_id();
            let now = now_unix_f64();
            let cache = CinemaSearchCache {
                query_label: clean_query.to_string(),
                items: items.clone(),
                requester: user_id,
                chat_id,
                trigger_msg_id: msg.id(),
                thread_id: reply.thread_id,
                index: 0,
                created_unix: now,
                mode_tag: String::from("search"),
                page: 1,
                sort_code: String::from("r"),
                type_code: match media_type {
                    Some("serie") => String::from("s"),
                    _ => String::from("a"),
                },
                genre_id: None,
            };
            {
                let mut map = state.cinema_search_cache.write().await;
                map.retain(|_, v| now - v.created_unix < 1800.0);
                map.insert(sid.clone(), cache);
            }

            delete_chat_messages(&state.bot, chat_id, &[wait_id]).await;

            // If search yields exactly one strong match, open its full cinema detail card directly.
            if items.len() == 1 {
                let first = &items[0];
                open_detail_view(
                    state,
                    chat_id,
                    None,
                    reply,
                    user_id,
                    &first.media_type,
                    first.id,
                    Some(&sid),
                )
                .await;
            } else {
                send_carousel_panel(state, chat_id, reply, &sid).await;
            }
        }
        Err(e) => {
            delete_chat_messages(&state.bot, chat_id, &[wait_id]).await;
            let err_html = format!(
                "<h4>{} خطا در ارتباط با سینما</h4><p>{}</p>",
                tag(emoji::WARN),
                escape_html(&e.to_string())
            );
            safe_reply_rich(state, chat_id, reply, err_html, None).await;
        }
    }
    true
}

pub async fn handle_callback(state: &Arc<AppState>, query: &CallbackQuery) -> bool {
    let Some(data) = query.data() else {
        return false;
    };
    if !data.starts_with("cin:") {
        return false;
    }
    let Some(chat_id) = query.chat_peer.as_ref().map(peer_to_bot_id) else {
        return false;
    };
    let msg_id = query.message_id.unwrap_or(0);
    let uid = query.user_id;
    let is_group = chat_id < 0;
    let parts: Vec<&str> = data.split(':').collect();

    match parts.as_slice() {
        ["cin", "x", req_str] => {
            let req_id: i64 = req_str.parse().unwrap_or(0);
            if req_id != 0
                && req_id != uid
                && !(is_group && has_group_player_permission(state, chat_id, uid, false).await)
            {
                answer_callback(state, query, Some("⛔ فقط درخواست کننده یا مدیر می تواند ببندد."), true).await;
                return true;
            }
            answer_callback(state, query, None, false).await;
            if msg_id != 0 {
                delete_chat_messages(&state.bot, chat_id, &[msg_id]).await;
            }
            let mention = user_mention_for(state, uid).await;
            let _ = safe_send_rich(
                state,
                chat_id,
                format!("<i>پنل سینما توسط {mention} بسته شد.</i>"),
                None,
            )
            .await;
            true
        }
        ["cin", "hub", req_str] => {
            let req_id: i64 = req_str.parse().unwrap_or(0);
            if !can_interact_menu(state, chat_id, uid, req_id).await {
                answer_callback(state, query, Some("⛔ این منو متعلق به درخواست کننده است."), true).await;
                return true;
            }
            if !ensure_module_enabled(state).await {
                answer_callback(state, query, Some("⚠️ بخش سینما توسط مالک ربات غیرفعال است."), true).await;
                return true;
            }
            answer_callback(state, query, None, false).await;
            let group = if is_group {
                state.db.get_group(chat_id).await.ok().flatten().unwrap_or_default()
            } else {
                GroupDoc::default()
            };
            let (html, rows) = build_cinema_hub_card(uid, is_group, &group);
            if msg_id != 0 {
                safe_edit_rich(state, chat_id, msg_id, html, Some(&rows), true).await;
            }
            true
        }
        ["cin", "b", req_str, sort_code, type_code, pg_str] => {
            let req_id: i64 = req_str.parse().unwrap_or(0);
            if !can_interact_menu(state, chat_id, uid, req_id).await {
                answer_callback(state, query, Some("⛔ این منو متعلق به درخواست کننده است."), true).await;
                return true;
            }
            let page: u32 = pg_str.parse().unwrap_or(1).clamp(1, 3);
            let sort = match *sort_code {
                "i" => "imdb_desc",
                "r" => "rating_desc",
                _ => "id_desc",
            };
            let (list_type, title_lbl) = match *type_code {
                "s" => ("series", "سریال های برتر"),
                _ if *sort_code == "i" => ("movies", "برترین فیلم های IMDb"),
                _ => ("movies", "تازه ترین فیلم ها"),
            };
            let title_lbl = match (*sort_code, *type_code) {
                ("n", "s") => "تازه ترین سریال ها",
                ("i", "s") => "برترین سریال های IMDb",
                ("n", _) => "تازه ترین فیلم ها",
                _ => title_lbl,
            };
            match cinema::browse_cinema(state, list_type, sort, page, None).await {
                Ok(items) if items.is_empty() => {
                    answer_callback(state, query, Some("موردی یافت نشد."), true).await;
                }
                Ok(items) => {
                    answer_callback(state, query, Some("🎬 نتایج آماده شد"), false).await;
                    let sid = short_id();
                    let now = now_unix_f64();
                    {
                        let mut map = state.cinema_search_cache.write().await;
                        map.retain(|_, v| now - v.created_unix < 1800.0);
                        map.insert(
                            sid.clone(),
                            CinemaSearchCache {
                                query_label: format!("{title_lbl} (صفحه {page})"),
                                items,
                                requester: uid,
                                chat_id,
                                trigger_msg_id: 0,
                                thread_id: None,
                                index: 0,
                                created_unix: now,
                                mode_tag: String::from("browse"),
                                page,
                                sort_code: (*sort_code).to_string(),
                                type_code: (*type_code).to_string(),
                                genre_id: None,
                            },
                        );
                    }
                    if msg_id != 0 {
                        delete_chat_messages(&state.bot, chat_id, &[msg_id]).await;
                    }
                    send_carousel_panel(state, chat_id, ReplyTarget::none(), &sid).await;
                }
                Err(e) => {
                    report_cinema_cb_error(state, query, chat_id, msg_id, uid, &e.to_string()).await;
                }
            }
            true
        }
        ["cin", "g", req_str, pg_str] => {
            let req_id: i64 = req_str.parse().unwrap_or(0);
            if !can_interact_menu(state, chat_id, uid, req_id).await {
                answer_callback(state, query, Some("⛔ این منو متعلق به درخواست کننده است."), true).await;
                return true;
            }
            let page: usize = pg_str.parse().unwrap_or(1).max(1);
            match cinema::fetch_genres(state).await {
                Ok(genres) if !genres.is_empty() => {
                    answer_callback(state, query, None, false).await;
                    let (html, rows) = build_genres_card(&genres, uid, page);
                    if msg_id != 0 {
                        safe_edit_rich(state, chat_id, msg_id, html, Some(&rows), true).await;
                    }
                }
                Ok(_) => {
                    answer_callback(state, query, Some("ژانری ثبت نشده است."), true).await;
                }
                Err(e) => {
                    report_cinema_cb_error(state, query, chat_id, msg_id, uid, &e.to_string()).await;
                }
            }
            true
        }
        ["cin", "gn", req_str, gid_str, pg_str] => {
            let req_id: i64 = req_str.parse().unwrap_or(0);
            if !can_interact_menu(state, chat_id, uid, req_id).await {
                answer_callback(state, query, Some("⛔ این منو متعلق به درخواست کننده است."), true).await;
                return true;
            }
            let gid: i64 = gid_str.parse().unwrap_or(0);
            let page: u32 = pg_str.parse().unwrap_or(1).clamp(1, 3);
            let genre_name = cinema::fetch_genres(state)
                .await
                .ok()
                .and_then(|list| list.into_iter().find(|g| g.id == gid).map(|g| g.title))
                .unwrap_or_else(|| format!("ژانر #{gid}"));

            let first_res = cinema::browse_cinema(state, "movies", "imdb_desc", page, Some(gid)).await;
            let items = match first_res {
                Ok(list) if !list.is_empty() => Ok(list),
                Ok(_) => cinema::browse_cinema(state, "series", "imdb_desc", page, Some(gid)).await,
                Err(e) => match cinema::browse_cinema(state, "series", "imdb_desc", page, Some(gid)).await {
                    Ok(slist) if !slist.is_empty() => Ok(slist),
                    _ => Err(e),
                },
            };
            let items = match items {
                Ok(list) if !list.is_empty() => list,
                Ok(_) => {
                    answer_callback(state, query, Some("در این ژانر عنوانی پیدا نشد."), true).await;
                    return true;
                }
                Err(e) => {
                    report_cinema_cb_error(state, query, chat_id, msg_id, uid, &e.to_string()).await;
                    return true;
                }
            };
            answer_callback(state, query, Some("🎭 نتایج ژانر آماده شد"), false).await;
            let sid = short_id();
            let now = now_unix_f64();
            {
                let mut map = state.cinema_search_cache.write().await;
                map.retain(|_, v| now - v.created_unix < 1800.0);
                map.insert(
                    sid.clone(),
                    CinemaSearchCache {
                        query_label: format!("ژانر {genre_name} (صفحه {page})"),
                        items,
                        requester: uid,
                        chat_id,
                        trigger_msg_id: 0,
                        thread_id: None,
                        index: 0,
                        created_unix: now,
                        mode_tag: String::from("genre"),
                        page,
                        sort_code: String::from("i"),
                        type_code: String::from("m"),
                        genre_id: Some(gid),
                    },
                );
            }
            if msg_id != 0 {
                delete_chat_messages(&state.bot, chat_id, &[msg_id]).await;
            }
            send_carousel_panel(state, chat_id, ReplyTarget::none(), &sid).await;
            true
        }
        ["cin", "nav", sid, dir] => {
            let updated = {
                let mut map = state.cinema_search_cache.write().await;
                let Some(entry) = map.get_mut(*sid) else {
                    drop(map);
                    answer_callback(state, query, Some("⌛ زمان این فهرست تمام شده است؛ دوباره جستجو کنید."), true).await;
                    return true;
                };
                if entry.chat_id != chat_id || !can_interact_menu(state, chat_id, uid, entry.requester).await {
                    drop(map);
                    answer_callback(state, query, Some("⛔ فقط درخواست کننده یا مدیر می تواند جابجا شود."), true).await;
                    return true;
                }
                let total = entry.items.len();
                if total == 0 {
                    return true;
                }
                entry.index = if *dir == "n" {
                    (entry.index + 1) % total
                } else {
                    (entry.index + total - 1) % total
                };
                Some((
                    entry.items[entry.index].clone(),
                    entry.index,
                    total,
                    entry.clone(),
                ))
            };
            answer_callback(state, query, None, false).await;
            if let Some((item, idx, total, cache)) = updated
                && msg_id != 0
            {
                edit_carousel_panel(state, chat_id, msg_id, sid, &item, idx, total, &cache).await;
            }
            true
        }
        ["cin", "bk", sid] => {
            let snap = {
                let map = state.cinema_search_cache.read().await;
                map.get(*sid).cloned()
            };
            let Some(cache) = snap else {
                answer_callback(state, query, Some("⌛ نتایج قبلی منقضی شده اند."), true).await;
                return true;
            };
            if cache.chat_id != chat_id || !can_interact_menu(state, chat_id, uid, cache.requester).await {
                answer_callback(state, query, Some("⛔ دسترسی ندارید."), true).await;
                return true;
            }
            answer_callback(state, query, None, false).await;
            if let Some(item) = cache.items.get(cache.index)
                && msg_id != 0
            {
                edit_carousel_panel(
                    state,
                    chat_id,
                    msg_id,
                    sid,
                    item,
                    cache.index,
                    cache.items.len(),
                    &cache,
                )
                .await;
            }
            true
        }
        ["cin", "o", sid, idx_str] => {
            let entry_opt = { state.cinema_search_cache.read().await.get(*sid).cloned() };
            let Some(cache) = entry_opt else {
                answer_callback(state, query, Some("⌛ نتایج جستجو منقضی شده اند."), true).await;
                return true;
            };
            if cache.chat_id != chat_id || !can_interact_menu(state, chat_id, uid, cache.requester).await {
                answer_callback(state, query, Some("⛔ این منو برای درخواست کننده است."), true).await;
                return true;
            }
            let idx: usize = idx_str.parse().unwrap_or(cache.index);
            let Some(summary) = cache.items.get(idx).cloned() else {
                answer_callback(state, query, Some("آیتم یافت نشد."), true).await;
                return true;
            };
            answer_callback(state, query, Some("🎬 در حال بارگذاری مشخصات…"), false).await;
            let reply = ReplyTarget {
                message_id: (cache.trigger_msg_id != 0).then_some(cache.trigger_msg_id),
                thread_id: cache.thread_id,
            };
            open_detail_view(
                state,
                chat_id,
                (msg_id != 0).then_some(msg_id),
                reply,
                uid,
                &summary.media_type,
                summary.id,
                Some(sid),
            )
            .await;
            true
        }
        ["cin", "dt", dk] => {
            let Some((media_type, item_id)) = cinema::parse_detail_cache_key(dk) else {
                return false;
            };
            answer_callback(state, query, Some("🎬 در حال بازکردن عنوان…"), false).await;
            if msg_id != 0 {
                delete_chat_messages(&state.bot, chat_id, &[msg_id]).await;
            }
            open_detail_view(
                state,
                chat_id,
                None,
                ReplyTarget::none(),
                uid,
                media_type,
                item_id,
                None,
            )
            .await;
            true
        }
        ["cin", "se", dk, se_str, pg_str] => {
            let Some((media_type, item_id)) = cinema::parse_detail_cache_key(dk) else {
                return false;
            };
            let se_idx: usize = se_str.parse().unwrap_or(0);
            let ep_page: usize = pg_str.parse().unwrap_or(1).max(1);
            let group = if is_group {
                state.db.get_group(chat_id).await.ok().flatten().unwrap_or_default()
            } else {
                GroupDoc::default()
            };
            match cinema::fetch_detail(state, media_type, item_id, group.effective_cinema_quality_pref()).await {
                Ok(detail) => {
                    answer_callback(state, query, None, false).await;
                    let cached_tg = state
                        .db
                        .find_cinema_cache_for_item(media_type, item_id, 0, 0)
                        .await
                        .ok()
                        .flatten()
                        .is_some();
                    let (html, rows) = build_detail_card(&detail, &group, se_idx, ep_page, None, is_group, cached_tg);
                    if msg_id != 0 {
                        safe_edit_rich(state, chat_id, msg_id, html, Some(&rows), true).await;
                    }
                }
                Err(e) => {
                    answer_callback(state, query, Some(truncate_chars(&e.to_string(), 180)), true)
                        .await;
                }
            }
            true
        }
        ["cin", "ep", dk, se_str, ep_str] => {
            let Some((media_type, item_id)) = cinema::parse_detail_cache_key(dk) else {
                return false;
            };
            let se_idx: usize = se_str.parse().unwrap_or(0);
            let ep_idx: usize = ep_str.parse().unwrap_or(0);
            let group = if is_group {
                state.db.get_group(chat_id).await.ok().flatten().unwrap_or_default()
            } else {
                GroupDoc::default()
            };
            match cinema::fetch_detail(state, media_type, item_id, group.effective_cinema_quality_pref()).await {
                Ok(detail) => {
                    let Some(season) = detail.seasons.get(se_idx) else {
                        answer_callback(state, query, Some("فصل انتخابی یافت نشد."), true).await;
                        return true;
                    };
                    let Some(episode) = season.episodes.get(ep_idx) else {
                        answer_callback(state, query, Some("قسمت انتخابی یافت نشد."), true).await;
                        return true;
                    };
                    answer_callback(state, query, None, false).await;
                    let cached_tg = state
                        .db
                        .find_cinema_cache_for_item("serie", item_id, se_idx + 1, ep_idx + 1)
                        .await
                        .ok()
                        .flatten()
                        .is_some();
                    let (html, rows) =
                        build_episode_card(&detail, season, episode, se_idx, ep_idx, &group, is_group, cached_tg);
                    if msg_id != 0 {
                        safe_edit_rich(state, chat_id, msg_id, html, Some(&rows), true).await;
                    }
                }
                Err(e) => {
                    answer_callback(state, query, Some(truncate_chars(&e.to_string(), 180)), true)
                        .await;
                }
            }
            true
        }
        ["cin", "tr", dk] => {
            if !is_group {
                answer_callback(state, query, Some("پخش زنده تیزر فقط داخل ویس چت گروه انجام می شود."), true).await;
                return true;
            }
            let Some((media_type, item_id)) = cinema::parse_detail_cache_key(dk) else {
                return false;
            };
            handle_stream_trigger(
                state,
                query,
                chat_id,
                msg_id,
                uid,
                media_type,
                item_id,
                None,
                None,
                0,
                true,
                false,
                false,
            )
            .await;
            true
        }
        ["cin", "pl", dk, se_str, ep_str, lk_str, rs_str] => {
            if !is_group {
                answer_callback(
                    state,
                    query,
                    Some("📺 پخش زنده فقط داخل ویس چت گروه فعال است؛ برای تماشا دکمه «ارسال ویدیو در تلگرام» را بزنید."),
                    true,
                )
                .await;
                return true;
            }
            let Some((media_type, item_id)) = cinema::parse_detail_cache_key(dk) else {
                return false;
            };
            let se_idx = (media_type == "serie")
                .then(|| se_str.parse::<usize>().ok())
                .flatten();
            let ep_idx = (media_type == "serie")
                .then(|| ep_str.parse::<usize>().ok())
                .flatten();
            let link_idx: usize = lk_str.parse().unwrap_or(0);
            let resume = *rs_str == "1";
            handle_stream_trigger(
                state,
                query,
                chat_id,
                msg_id,
                uid,
                media_type,
                item_id,
                se_idx,
                ep_idx,
                link_idx,
                false,
                resume,
                false,
            )
            .await;
            true
        }
        ["cin", "au", dk, se_str, ep_str, lk_str, rs_str] => {
            if !is_group {
                answer_callback(
                    state,
                    query,
                    Some("🎧 پخش زنده فقط داخل ویس چت گروه فعال است؛ در پی وی گزینه ارسال ویدیو را بزنید."),
                    true,
                )
                .await;
                return true;
            }
            let Some((media_type, item_id)) = cinema::parse_detail_cache_key(dk) else {
                return false;
            };
            let se_idx = (media_type == "serie")
                .then(|| se_str.parse::<usize>().ok())
                .flatten();
            let ep_idx = (media_type == "serie")
                .then(|| ep_str.parse::<usize>().ok())
                .flatten();
            let link_idx: usize = lk_str.parse().unwrap_or(0);
            let resume = *rs_str == "1";
            handle_stream_trigger(
                state,
                query,
                chat_id,
                msg_id,
                uid,
                media_type,
                item_id,
                se_idx,
                ep_idx,
                link_idx,
                false,
                resume,
                true,
            )
            .await;
            true
        }
        ["cin", "tg", dk, se_str, ep_str, lk_str] => {
            let Some((media_type, item_id)) = cinema::parse_detail_cache_key(dk) else {
                return false;
            };
            let se_idx = (media_type == "serie")
                .then(|| se_str.parse::<usize>().ok())
                .flatten();
            let ep_idx = (media_type == "serie")
                .then(|| ep_str.parse::<usize>().ok())
                .flatten();
            let link_idx: usize = lk_str.parse().unwrap_or(0);
            handle_telegram_video_delivery(
                state,
                query,
                chat_id,
                uid,
                media_type,
                item_id,
                se_idx,
                ep_idx,
                link_idx,
            )
            .await;
            true
        }
        ["cin", "rq", req_key] => {
            if !is_group {
                return true;
            }
            if !has_group_player_permission(state, chat_id, uid, false).await {
                answer_callback(state, query, Some("⛔ فقط مدیران پلیر می توانند درخواست پخش را تایید کنند."), true).await;
                return true;
            }
            let req_opt = { state.cinema_stream_reqs.write().await.remove(*req_key) };
            let Some(req) = req_opt else {
                answer_callback(state, query, Some("⌛ این درخواست قبلا بررسی یا منقضی شده است."), true).await;
                return true;
            };
            if req.chat_id != chat_id || now_unix_f64() - req.created_unix > 3600.0 {
                answer_callback(state, query, Some("⌛ این درخواست منقضی یا نامعتبر شده است."), true).await;
                return true;
            }
            let group = state.db.get_group(chat_id).await.ok().flatten().unwrap_or_default();
            let Ok(detail) = cinema::fetch_detail(
                state,
                &req.media_type,
                req.item_id,
                group.effective_cinema_quality_pref(),
            )
            .await
            else {
                answer_callback(state, query, Some("❌ دریافت اطلاعات عنوان از سرور ناموفق بود."), true).await;
                return true;
            };
            launch_cinema_playback(
                state,
                Some(query),
                chat_id,
                msg_id,
                ReplyTarget::none(),
                req.requester_id,
                &detail,
                &group,
                req.season_idx,
                req.episode_idx,
                req.link_idx,
                req.is_trailer,
                req.resume_pos.is_some(),
                false,
                Some(&req.requester_mention),
            )
            .await;
            true
        }
        ["cin", "rqr", req_key] => {
            if !is_group || !has_group_player_permission(state, chat_id, uid, false).await {
                answer_callback(state, query, Some("⛔ فقط مدیران پلیر مجاز هستند."), true).await;
                return true;
            }
            state.cinema_stream_reqs.write().await.remove(*req_key);
            answer_callback(state, query, Some("❌ درخواست رد شد."), false).await;
            let rejector = user_mention_for(state, uid).await;
            if msg_id != 0 {
                safe_edit_rich(
                    state,
                    chat_id,
                    msg_id,
                    format!("<i>درخواست پخش توسط {rejector} رد شد.</i>"),
                    None,
                    true,
                )
                .await;
            }
            true
        }
        ["cin", "bm", _req_str] => {
            if !is_group {
                answer_callback(state, query, Some("بوکمارک فقط مخصوص گروه است."), true).await;
                return true;
            }
            answer_callback(state, query, None, false).await;
            let group = state.db.get_group(chat_id).await.ok().flatten().unwrap_or_default();
            let is_admin = has_group_player_permission(state, chat_id, uid, false).await;
            let (html, rows) = build_bookmarks_card(&group, uid, is_admin);
            if msg_id != 0 {
                safe_edit_rich(state, chat_id, msg_id, html, Some(&rows), true).await;
            }
            true
        }
        ["cin", "bmclr"] => {
            if !is_group || !has_group_player_permission(state, chat_id, uid, false).await {
                answer_callback(state, query, Some("⛔ فقط مدیران می توانند لیست بوکمارک را پاک کنند."), true).await;
                return true;
            }
            if let Ok(Some(group)) = state.db.get_group(chat_id).await {
                for bm in &group.cinema_bookmarks {
                    let _ = state.db.remove_group_cinema_bookmark(chat_id, &bm.key).await;
                }
            }
            answer_callback(state, query, Some("🗑 لیست ادامه تماشا پاک شد."), false).await;
            let fresh = state.db.get_group(chat_id).await.ok().flatten().unwrap_or_default();
            let (html, rows) = build_bookmarks_card(&fresh, uid, true);
            if msg_id != 0 {
                safe_edit_rich(state, chat_id, msg_id, html, Some(&rows), true).await;
            }
            true
        }
        ["cin", "cfg"] => {
            if !is_group || !has_group_player_permission(state, chat_id, uid, false).await {
                answer_callback(
                    state,
                    query,
                    Some("⛔ فقط مدیران پلیر و مالک گروه به تنظیمات دسترسی سینما مجاز هستند."),
                    true,
                )
                .await;
                return true;
            }
            answer_callback(state, query, None, false).await;
            let group = state.db.get_group(chat_id).await.ok().flatten().unwrap_or_default();
            let (html, rows) = build_group_settings_card(&group);
            if msg_id != 0 {
                safe_edit_rich(state, chat_id, msg_id, html, Some(&rows), true).await;
            }
            true
        }
        ["cin", "cf", field] => {
            if !is_group || !has_group_player_permission(state, chat_id, uid, false).await {
                answer_callback(
                    state,
                    query,
                    Some("⛔ فقط مدیران پلیر و مالک گروه می توانند این تنظیمات را تغییر دهند."),
                    true,
                )
                .await;
                return true;
            }
            let Ok(Some(mut group)) = state.db.get_group(chat_id).await else {
                answer_callback(state, query, Some("گروه یافت نشد."), true).await;
                return true;
            };
            match *field {
                "en" => {
                    group.cinema_enabled = !group.cinema_enabled;
                    let _ = state
                        .db
                        .set_group_cinema_bool(chat_id, "cinema_enabled", group.cinema_enabled)
                        .await;
                }
                "acc" => {
                    let next = match group.effective_cinema_access_mode() {
                        "browse_all" => "everyone",
                        "everyone" => "admins",
                        _ => "browse_all",
                    };
                    group.cinema_access_mode = next.to_string();
                    let _ = state
                        .db
                        .set_group_cinema_str(chat_id, "cinema_access_mode", next)
                        .await;
                }
                "an" => {
                    group.cinema_auto_next = !group.cinema_auto_next;
                    let _ = state
                        .db
                        .set_group_cinema_bool(chat_id, "cinema_auto_next", group.cinema_auto_next)
                        .await;
                }
                "ql" => {
                    let next = match group.effective_cinema_quality_pref() {
                        "balanced" => "eco",
                        "eco" => "dubbed",
                        "dubbed" => "audio",
                        "audio" => "high",
                        _ => "balanced",
                    };
                    group.cinema_quality_pref = next.to_string();
                    let _ = state
                        .db
                        .set_group_cinema_str(chat_id, "cinema_quality_pref", next)
                        .await;
                }
                _ => {}
            }
            answer_callback(state, query, Some("✅ تنظیمات ذخیره شد"), false).await;
            let (html, rows) = build_group_settings_card(&group);
            if msg_id != 0 {
                safe_edit_rich(state, chat_id, msg_id, html, Some(&rows), true).await;
            }
            true
        }
        _ => false,
    }
}

async fn ensure_module_enabled(state: &AppState) -> bool {
    state
        .db
        .get_module_settings()
        .await
        .map(|m| m.cinema)
        .unwrap_or(true)
}

async fn ensure_cinema_entry_allowed(
    state: &Arc<AppState>,
    group_id: Option<i64>,
    user_id: i64,
    reply: ReplyTarget,
) -> bool {
    let target_chat = group_id.unwrap_or(user_id);
    if !ensure_module_enabled(state).await {
        safe_reply_rich(
            state,
            target_chat,
            reply,
            format!(
                "<h4>{} بخش سینما غیرفعال است</h4><p>سرویس فیلم و سریال موقتا توسط مالک ربات غیرفعال شده است.</p>",
                tag(emoji::LOCK)
            ),
            None,
        )
        .await;
        return false;
    }

    if let Some(cid) = group_id {
        let is_admin = has_group_player_permission(state, cid, user_id, false).await;
        if let Ok(Some(group)) = state.db.get_group(cid).await {
            if !group.cinema_enabled && !is_admin {
                safe_reply_rich(
                    state,
                    cid,
                    reply,
                    format!(
                        "<h4>{} سینما در این گروه غیرفعال است</h4><p>مدیران این گروه بخش فیلم و سریال را موقتا بسته اند.</p>",
                        tag(emoji::LOCK)
                    ),
                    None,
                )
                .await;
                return false;
            }
            if group.effective_cinema_access_mode() == "admins" && !is_admin {
                safe_reply_rich(
                    state,
                    cid,
                    reply,
                    format!(
                        "<h4>{} محدودیت دسترسی</h4><p>در این گروه فقط مدیران و معاونین پلیر می توانند فیلم جستجو یا پخش کنند.</p>",
                        tag(emoji::BAN)
                    ),
                    None,
                )
                .await;
                return false;
            }
        }
    }

    check_join_status(state, group_id, user_id, reply, group_id.is_some(), true).await
}

async fn can_interact_menu(state: &AppState, chat_id: i64, uid: i64, owner_uid: i64) -> bool {
    if owner_uid == 0 || uid == owner_uid {
        return true;
    }
    chat_id < 0 && has_group_player_permission(state, chat_id, uid, false).await
}

async fn send_carousel_panel(state: &AppState, chat_id: i64, reply: ReplyTarget, sid: &str) {
    let snap = { state.cinema_search_cache.read().await.get(sid).cloned() };
    let Some(cache) = snap else {
        return;
    };
    let Some(item) = cache.items.get(cache.index) else {
        return;
    };
    let thumb = load_thumb_bytes(state, item.poster_url()).await;
    let html = format_carousel_html(&cache, item, cache.index, cache.items.len(), thumb.is_some());
    let rows = build_carousel_buttons(sid, cache.index, &cache);
    let media = thumb
        .map(|b| vec![RichMediaAttachment::photo_bytes("thumb", "poster.jpg", b)])
        .unwrap_or_default();
    safe_reply_rich_with_media(state, chat_id, reply, html, &media, Some(&rows)).await;
}

#[allow(clippy::too_many_arguments)]
async fn edit_carousel_panel(
    state: &AppState,
    chat_id: i64,
    msg_id: i32,
    sid: &str,
    item: &CinemaSummary,
    idx: usize,
    total: usize,
    cache: &CinemaSearchCache,
) {
    let thumb = load_thumb_bytes(state, item.poster_url()).await;
    let html = format_carousel_html(cache, item, idx, total, thumb.is_some());
    let rows = build_carousel_buttons(sid, idx, cache);
    let media = thumb
        .map(|b| vec![RichMediaAttachment::photo_bytes("thumb", "poster.jpg", b)])
        .unwrap_or_default();
    safe_edit_rich_with_media(state, chat_id, msg_id, html, &media, Some(&rows), false).await;
}

#[allow(clippy::too_many_arguments)]
async fn open_detail_view(
    state: &AppState,
    chat_id: i64,
    existing_msg_id: Option<i32>,
    reply: ReplyTarget,
    uid: i64,
    media_type: &str,
    item_id: i64,
    from_sid: Option<&str>,
) {
    let is_group = chat_id < 0;
    let group = if is_group {
        state.db.get_group(chat_id).await.ok().flatten().unwrap_or_default()
    } else {
        GroupDoc::default()
    };

    match cinema::fetch_detail(state, media_type, item_id, group.effective_cinema_quality_pref()).await {
        Ok(detail) => {
            let cached_tg = state
                .db
                .find_cinema_cache_for_item(media_type, item_id, 0, 0)
                .await
                .ok()
                .flatten()
                .is_some();
            let (html, rows) =
                build_detail_card(&detail, &group, 0, 1, from_sid, is_group, cached_tg);
            let thumb = load_thumb_bytes(state, detail.hero_image_url()).await;
            let with_photo = thumb.is_some();
            let final_html = if with_photo {
                format!("<figure><img src=\"tg://photo?id=thumb\"/></figure>{html}")
            } else {
                html
            };
            let media = thumb
                .map(|b| vec![RichMediaAttachment::photo_bytes("thumb", "cover.jpg", b)])
                .unwrap_or_default();
            if let Some(mid) = existing_msg_id {
                safe_edit_rich_with_media(state, chat_id, mid, final_html, &media, Some(&rows), true)
                    .await;
            } else {
                safe_reply_rich_with_media(state, chat_id, reply, final_html, &media, Some(&rows))
                    .await;
            }
        }
        Err(e) => {
            let err_html = format!(
                "<h4>{} خطا در دریافت مشخصات</h4><p>{}</p>",
                tag(emoji::WARN),
                escape_html(&e.to_string())
            );
            let rows = vec![vec![Btn::cb_icon(
                emoji::BACK,
                "مرکز سینما",
                format!("cin:hub:{uid}"),
            )]];
            if let Some(mid) = existing_msg_id {
                delete_chat_messages(&state.bot, chat_id, &[mid]).await;
            }
            safe_reply_rich(state, chat_id, reply, err_html, Some(&rows)).await;
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn handle_stream_trigger(
    state: &Arc<AppState>,
    query: &CallbackQuery,
    chat_id: i64,
    msg_id: i32,
    uid: i64,
    media_type: &str,
    item_id: i64,
    season_idx: Option<usize>,
    episode_idx: Option<usize>,
    link_idx: usize,
    is_trailer: bool,
    resume_from_bookmark: bool,
    force_audio_only: bool,
) {
    if !ensure_module_enabled(state).await {
        answer_callback(state, query, Some("⚠️ بخش سینما توسط مالک ربات غیرفعال است."), true).await;
        return;
    }

    let group = state.db.get_group(chat_id).await.ok().flatten().unwrap_or_default();
    let is_admin = has_group_player_permission(state, chat_id, uid, false).await;
    if !group.cinema_enabled && !is_admin {
        answer_callback(state, query, Some("🔒 سینما در این گروه غیرفعال است."), true).await;
        return;
    }

    let policy = group.effective_cinema_access_mode();
    if policy == "admins" && !is_admin {
        answer_callback(
            state,
            query,
            Some("⛔ در این گروه فقط مدیران پلیر اجازه پخش فیلم دارند."),
            true,
        )
        .await;
        return;
    }

    let Ok(detail) =
        cinema::fetch_detail(state, media_type, item_id, group.effective_cinema_quality_pref()).await
    else {
        answer_callback(state, query, Some("❌ دریافت لینک از سرور ناموفق بود."), true).await;
        return;
    };

    if policy == "browse_all" && !is_admin {
        let req_id = short_id();
        let req_mention = user_mention_for(state, uid).await;
        let ep_note = if is_trailer {
            String::from("تیزر (تریلر)")
        } else if let (Some(si), Some(ei)) = (season_idx, episode_idx) {
            detail
                .seasons
                .get(si)
                .and_then(|s| s.episodes.get(ei).map(|e| format!("{} • {}", s.title, e.title)))
                .unwrap_or_default()
        } else {
            String::from("نسخه کامل فیلم")
        };
        let bm_pos = if resume_from_bookmark && !is_trailer {
            let bkey = cinema::bookmark_key(media_type, item_id, season_idx, episode_idx);
            group
                .cinema_bookmarks
                .iter()
                .find(|b| b.key == bkey)
                .map(|b| b.position_sec)
        } else {
            None
        };
        let now = now_unix_f64();
        let mut req_map = state.cinema_stream_reqs.write().await;
        req_map.retain(|_, v| now - v.created_unix < 3600.0);
        req_map.insert(
            req_id.clone(),
            CinemaStreamRequest {
                chat_id,
                requester_id: uid,
                requester_mention: req_mention.clone(),
                media_type: media_type.to_string(),
                item_id,
                season_idx,
                episode_idx,
                link_idx,
                is_trailer,
                resume_pos: bm_pos,
                created_unix: now,
            },
        );
        drop(req_map);
        answer_callback(
            state,
            query,
            Some("📩 درخواست شما برای تایید مدیران گروه ارسال شد."),
            true,
        )
        .await;

        let sub = if ep_note.is_empty() {
            String::new()
        } else {
            format!("<p>بخش: <b>{}</b></p>", escape_html(&ep_note))
        };
        let card = format!(
            "<h4>{} درخواست پخش فیلم در ویس چت</h4>\
             <p>کاربر {req_mention} درخواست پخش <b>{}</b> را دارد.</p>\
             {sub}\
             <footer>حالت دسترسی گروه روی «پخش فقط مدیران» است؛ یکی از مدیران با دکمه زیر تایید کند</footer>",
            tag(emoji::VIDEO),
            escape_html(&detail.summary.display_title())
        );
        let rows = vec![vec![
            Btn::cb_icon(emoji::CHECK, "تایید و پخش در ویس چت", format!("cin:rq:{req_id}")),
            Btn::cb_icon(emoji::CLOSE, "رد", format!("cin:rqr:{req_id}")),
        ]];
        safe_send_rich(state, chat_id, card, Some(&rows)).await;
        return;
    }

    launch_cinema_playback(
        state,
        Some(query),
        chat_id,
        msg_id,
        ReplyTarget::none(),
        uid,
        &detail,
        &group,
        season_idx,
        episode_idx,
        link_idx,
        is_trailer,
        resume_from_bookmark,
        force_audio_only,
        None,
    )
    .await;
}

#[allow(clippy::too_many_arguments)]
async fn launch_cinema_playback(
    state: &Arc<AppState>,
    query: Option<&CallbackQuery>,
    chat_id: i64,
    callback_msg_id: i32,
    reply: ReplyTarget,
    operator_uid: i64,
    detail: &CinemaDetail,
    group: &GroupDoc,
    season_idx: Option<usize>,
    episode_idx: Option<usize>,
    link_idx: usize,
    is_trailer: bool,
    resume_from_bookmark: bool,
    force_audio_only: bool,
    requester_mention_override: Option<&str>,
) {
    let Some(sel) = resolve_playable_candidates(detail, season_idx, episode_idx, link_idx, is_trailer)
    else {
        if let Some(q) = query {
            answer_callback(state, q, Some("❌ لینک قابل پخشی برای این مورد یافت نشد."), true)
                .await;
        }
        return;
    };

    let (ok, err_text, show_btn) = ensure_helper_ready(state, chat_id, true).await;
    if !ok {
        if let Some(q) = query {
            answer_callback(state, q, None, false).await;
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

    let already_playing = state.current_playing.read().await.contains_key(&chat_id);
    if already_playing && !group.queue_mode {
        if let Some(q) = query {
            answer_callback(
                state,
                q,
                Some("رسانه دیگری در حال پخش است؛ برای صف پخش لیست انتظار را فعال کنید."),
                true,
            )
            .await;
        }
        return;
    }

    let audio_only_mode = force_audio_only || group.effective_cinema_quality_pref() == "audio";
    let mut video_permit_opt = None;
    if !already_playing && !audio_only_mode {
        match state.try_acquire_video_permit() {
            Some(permit) => video_permit_opt = Some(permit),
            None => {
                if let Some(q) = query {
                    answer_callback(
                        state,
                        q,
                        Some("⚠️ ظرفیت استریم هم‌زمان ویدیو پر است؛ گزینه‌های فوری نمایش داده شد."),
                        false,
                    )
                    .await;
                }
                let (used, max) = state.video_vc_limits();
                let dk = detail.cache_key();
                let se_num = season_idx.unwrap_or(0);
                let ep_num = episode_idx.unwrap_or(0);
                let rs_num = usize::from(resume_from_bookmark);
                let warn = tag(emoji::WARN);
                let html = format!(
                    "<h4>{warn} تکمیل ظرفیت استریم هم‌زمان ویدیو ({used}/{max})</h4>\
                     <p>برای حفظ کیفیت و بدون لگ ماندن ویس‌کال سایر گروه‌ها، هم‌اکنون حداکثر <b>{max}</b> استریم تصویری فعال است.<br/>\
                     می‌توانید همین حالا با <b>مصرف بسیار کم</b> نسخه صوتی را در ویس‌کال پخش کنید یا فایل کامل ویدیو را داخل تلگرام دریافت نمایید:</p>"
                );
                let rows = vec![
                    vec![Btn::cb_icon(
                        emoji::MUSIC,
                        "پخش صوتی فوری در ویس‌کال (بدون انتظار)",
                        format!("cin:au:{dk}:{se_num}:{ep_num}:{link_idx}:{rs_num}"),
                    )],
                    vec![Btn::cb_icon(
                        emoji::INBOX,
                        "دریافت ویدیو داخل تلگرام",
                        format!("cin:tg:{dk}:{se_num}:{ep_num}:{link_idx}"),
                    )],
                ];
                safe_reply_rich(state, chat_id, reply, html, Some(&rows)).await;
                return;
            }
        }
    }

    if !already_playing {
        let slot = state.resolve_helper_for_chat(chat_id).await;
        let client = slot.as_ref().map(|s| &s.client).unwrap_or(&state.assistant);
        if let Err(e) = ensure_active_group_call(client, chat_id).await {
            drop(video_permit_opt);
            if let Some(q) = query {
                answer_callback(state, q, None, false).await;
            }
            let err_out = friendly_error(&e, "استریم سینما");
            let low = e.to_lowercase();
            let rows = ["channel_invalid", "channel_private", "chat_admin_required", "banned", "usernotparticipant"]
                .iter()
                .any(|k| low.contains(k))
                .then(add_helper_rows);
            safe_reply_rich(state, chat_id, reply, err_out, rows.as_deref()).await;
            return;
        }
    }

    if let Some(q) = query {
        answer_callback(
            state,
            q,
            Some(if audio_only_mode {
                "🎧 در حال اتصال پخش صوتی سینما…"
            } else {
                "🎬 در حال اتصال استریم سینما…"
            }),
            false,
        )
        .await;
    }

    let req_mention = match requester_mention_override {
        Some(m) => m.to_string(),
        None => user_mention_for(state, operator_uid).await,
    };

    let mut start_offset = 0_i64;
    if resume_from_bookmark && !is_trailer {
        let bkey = cinema::bookmark_key(
            &detail.summary.media_type,
            detail.summary.id,
            season_idx,
            episode_idx,
        );
        if let Some(bm) = group.cinema_bookmarks.iter().find(|b| b.key == bkey)
            && bm.position_sec > 15
        {
            start_offset = bm.position_sec;
        }
    }

    let primary_quality = &sel.candidates[0].quality;
    let status_html = format!(
        "<h4>{} در حال راه اندازی {} سینما…</h4><p><b>{}</b><br/>کیفیت: <code>{}</code>{}</p>",
        if audio_only_mode {
            tag(emoji::MUSIC)
        } else {
            tag(emoji::VIDEO)
        },
        if audio_only_mode {
            "پخش صوتی"
        } else {
            "استریم"
        },
        escape_html(&sel.panel_title),
        escape_html(primary_quality),
        if start_offset > 0 {
            format!(" • ادامه از <code>{}</code>", format_hhmmss(start_offset))
        } else {
            String::new()
        }
    );
    let Some(status_msg_id) = safe_reply_rich(state, chat_id, reply, status_html, None).await else {
        drop(video_permit_opt);
        return;
    };

    let Some((link, playable_url, probed)) = select_working_stream(state, &sel.candidates).await else {
        drop(video_permit_opt);
        let dk = detail.cache_key();
        let se_num = season_idx.unwrap_or(0);
        let ep_num = episode_idx.unwrap_or(0);
        let fallback_rows = vec![vec![Btn::cb_icon(
            emoji::INBOX,
            "تلاش با ارسال ویدیو داخل تلگرام",
            format!("cin:tg:{dk}:{se_num}:{ep_num}:0"),
        )]];
        delete_chat_messages(&state.bot, chat_id, &[status_msg_id]).await;
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!(
                "<h4>{} دریافت استریم ناموفق بود</h4><p>سرور یا لینک فعلی <b>{}</b> در حال حاضر پاسخ نداد یا قابل پخش نبود؛ کیفیت دیگری یا ارسال داخل تلگرام را امتحان کنید.</p>",
                tag(emoji::WARN),
                escape_html(&sel.panel_title)
            ),
            Some(&fallback_rows),
        )
        .await;
        return;
    };

    let dur_secs = if sel.duration_secs > 0 {
        sel.duration_secs
    } else {
        probed.duration.map(|d| d.as_secs() as i64).unwrap_or(0)
    };
    let panel_title = sel.panel_title;
    let ep_label = sel.ep_label;
    let next_ep_hint = sel.next_ep_hint;

    let meta = CinemaPlaybackMeta {
        media_type: detail.summary.media_type.clone(),
        item_id: detail.summary.id,
        title: detail.summary.display_title(),
        episode_title: ep_label.clone(),
        season_idx,
        episode_idx,
        quality_label: link.quality.clone(),
        is_trailer,
    };

    let lock = state.chat_lock(chat_id).await;
    let _guard = lock.lock().await;

    if state.current_playing.read().await.contains_key(&chat_id) {
        drop(video_permit_opt);
        let latest_queue_mode = state
            .db
            .get_group(chat_id)
            .await
            .ok()
            .flatten()
            .is_some_and(|g| g.queue_mode);
        if !latest_queue_mode {
            drop(_guard);
            delete_chat_messages(&state.bot, chat_id, &[status_msg_id]).await;
            safe_reply_rich(
                state,
                chat_id,
                reply,
                format!(
                    "<h4>{} پخش فعال</h4><p>رسانه دیگری هم اکنون در حال پخش است.</p>",
                    tag(emoji::VOL_UP)
                ),
                None,
            )
            .await;
            return;
        }

        let item = QueueItem {
            path: link.url.clone(),
            title: panel_title.clone(),
            duration: dur_secs,
            has_video: !audio_only_mode && probed.has_video,
            track_type: format!(
                "{} ({})",
                if audio_only_mode {
                    "سینما صوتی"
                } else {
                    "سینما"
                },
                link.quality
            ),
            requester_id: Some(operator_uid),
            requester_name: Some(req_mention.clone()),
            size_str: Some(link.quality.clone()),
            download_url: Some(link.url.clone()),
            file_id: None,
            cinema_meta: Some(meta),
        };
        let _ = state.db.push_group_queue(chat_id, &item).await;
        let queue_titles: Vec<String> = state
            .db
            .get_group(chat_id)
            .await
            .ok()
            .flatten()
            .map(|g| g.queue.into_iter().map(|q| q.title).collect())
            .unwrap_or_default();
        drop(_guard);
        delete_chat_messages(&state.bot, chat_id, &[status_msg_id]).await;
        safe_reply_rich(
            state,
            chat_id,
            reply,
            format!(
                "<h4>{} به صف پخش اضافه شد</h4><p><b>{}</b> در نوبت پخش قرار گرفت.</p>{}",
                tag(emoji::NOTE),
                escape_html(&panel_title),
                texts::queue_list_html(&queue_titles)
            ),
            None,
        )
        .await;
        controls::update_interface(state, chat_id, true).await;
        return;
    }

    let wants_video = !audio_only_mode && probed.has_video;
    if !wants_video {
        if let Some(p) = video_permit_opt.take() {
            p.release();
        }
    } else if video_permit_opt.is_none() {
        video_permit_opt = state.try_acquire_video_permit();
    }
    let effective_video = wants_video && video_permit_opt.is_some();
    let vc_profile = if effective_video {
        if group.effective_cinema_quality_pref() == "eco" {
            state.config.eco_video_profile()
        } else {
            state.config.default_video_profile()
        }
    } else {
        if let Some(p) = video_permit_opt.take() {
            p.release();
        }
        tgcalls::VideoProfile::audio_only()
    };

    let had_existing_stream = state.current_playing.read().await.contains_key(&chat_id);
    let mut play_res = play_with_retry_at_profile(
        state,
        chat_id,
        &playable_url,
        Duration::from_secs(start_offset.max(0) as u64),
        true,
        Some(vc_profile),
    )
    .await;
    if play_res.is_err() && start_offset > 0 {
        start_offset = 0;
        play_res = play_with_retry_at_profile(
            state,
            chat_id,
            &playable_url,
            Duration::ZERO,
            true,
            Some(vc_profile),
        )
        .await;
    }

    if let Err(e) = play_res {
        drop(video_permit_opt);
        drop(_guard);
        let err_out = friendly_error(&e, "استریم سینما");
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
            safe_reply_rich(state, chat_id, reply, err_out, Some(&add_helper_rows())).await;
            return;
        }
        delete_chat_messages(&state.bot, chat_id, &[status_msg_id]).await;
        safe_reply_rich(state, chat_id, reply, err_out, None).await;
        return;
    }

    let active_hid = state
        .resolve_helper_for_chat(chat_id)
        .await
        .map(|h| h.user_id)
        .unwrap_or(0);
    let run_id = next_run_id();
    let mode_tag = if !effective_video { " • نسخه صوتی" } else { "" };
    let heading = if is_trailer {
        String::from("پخش تیزر در ویس چت")
    } else if detail.summary.is_series() {
        format!("پخش زنده سریال در ویس چت{mode_tag}")
    } else {
        format!("پخش زنده فیلم در ویس چت{mode_tag}")
    };
    let source_val = if let Some(ref hint) = next_ep_hint
        && group.cinema_auto_next
        && !is_trailer
    {
        format!("سینما • {}{mode_tag} ({hint})", link.quality)
    } else {
        format!("سینما • {}{mode_tag}", link.quality)
    };

    let pb = PlaybackState {
        path: playable_url,
        title: panel_title.clone(),
        duration: dur_secs,
        size_str: link.quality.clone(),
        started_at: Instant::now(),
        start_unix: now_unix_f64(),
        offset: start_offset,
        panel_msg_id: None,
        panel_collapsed: false,
        panel_heading: heading.clone(),
        panel_source_label: String::from("منبع"),
        panel_source_value: source_val.clone(),
        panel_requester_html: req_mention.clone(),
        helper_id: active_hid,
        is_muted: false,
        is_paused: false,
        volume: 100,
        speed: 1.0,
        is_looping: false,
        requester_id: Some(operator_uid),
        run_id,
        has_video: effective_video,
        download_url: Some(link.url.clone()),
        telegram_source: None,
        legacy_file_id: None,
        platform_label: String::from("سینما"),
        suppress_end_until: if had_existing_stream {
            now_unix_f64() + 1.5
        } else {
            0.0
        },
        cinema_meta: Some(meta),
        video_permit: video_permit_opt,
    };
    state.current_playing.write().await.insert(chat_id, pb);
    drop(_guard);

    delete_chat_messages(&state.bot, chat_id, &[status_msg_id]).await;
    if callback_msg_id != 0 {
        let _ = callback_msg_id; // Keep preview card cleanly available unless user closes it
    }

    let rows = player_rows(
        chat_id,
        dur_secs,
        start_offset,
        false,
        100,
        false,
        false,
        0,
        dur_secs >= 3600,
    );
    if let Some(pid) = send_player_panel(
        state,
        chat_id,
        reply,
        &heading,
        &panel_title,
        "منبع",
        &source_val,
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
}

/// Attempts to auto-play the next episode of a series while caller already holds `state.chat_lock(chat_id)`.
pub async fn try_auto_next_episode_locked(
    state: &Arc<AppState>,
    chat_id: i64,
    ended_meta: &CinemaPlaybackMeta,
    prev_helper_id: i64,
    requester_id: Option<i64>,
    requester_html: &str,
) -> bool {
    if ended_meta.is_trailer || ended_meta.media_type != "serie" {
        return false;
    }
    let (Some(se_idx), Some(ep_idx)) = (ended_meta.season_idx, ended_meta.episode_idx) else {
        return false;
    };
    let Ok(Some(group)) = state.db.get_group(chat_id).await else {
        return false;
    };
    if !group.cinema_enabled || !group.cinema_auto_next {
        return false;
    }

    let Ok(detail) = cinema::fetch_detail(
        state,
        "serie",
        ended_meta.item_id,
        group.effective_cinema_quality_pref(),
    )
    .await
    else {
        return false;
    };

    let (next_se, next_ep) = if detail
        .seasons
        .get(se_idx)
        .and_then(|s| s.episodes.get(ep_idx + 1))
        .is_some()
    {
        (se_idx, ep_idx + 1)
    } else if detail
        .seasons
        .get(se_idx + 1)
        .and_then(|s| s.episodes.first())
        .is_some()
    {
        (se_idx + 1, 0)
    } else {
        return false;
    };

    let Some(sel) = resolve_playable_candidates(&detail, Some(next_se), Some(next_ep), 0, false)
    else {
        return false;
    };

    let Some((link, playable_url, probed)) = select_working_stream(state, &sel.candidates).await else {
        return false;
    };

    let dur_secs = if sel.duration_secs > 0 {
        sel.duration_secs
    } else {
        probed.duration.map(|d| d.as_secs() as i64).unwrap_or(0)
    };
    let panel_title = sel.panel_title;
    let ep_label = sel.ep_label;

    {
        let mut map = state.current_playing.write().await;
        if let Some(entry) = map.get_mut(&chat_id) {
            entry.suppress_end_until = now_unix_f64() + 1.5;
        }
    }

    let prev_permit = {
        let mut map = state.current_playing.write().await;
        map.get_mut(&chat_id)
            .and_then(|entry| entry.video_permit.take())
    };
    let audio_pref = group.effective_cinema_quality_pref() == "audio";
    let (effective_video, next_permit, mut next_profile) =
        acquire_or_reuse_video_permit(state, prev_permit, !audio_pref && probed.has_video);
    if effective_video && group.effective_cinema_quality_pref() == "eco" {
        next_profile = state.config.eco_video_profile();
    }

    if let Err(e) = play_with_retry_at_profile(
        state,
        chat_id,
        &playable_url,
        Duration::ZERO,
        false,
        Some(next_profile),
    )
    .await
    {
        drop(next_permit);
        tracing::warn!("Cinema auto-next failed in {chat_id}: {e}");
        return false;
    }

    let new_run_id = next_run_id();
    let heading = String::from("پخش خودکار قسمت بعدی");
    let source_val = format!("سینما • {}", link.quality);
    let active_hid = if prev_helper_id != 0 {
        prev_helper_id
    } else {
        state
            .resolve_helper_for_chat(chat_id)
            .await
            .map(|h| h.user_id)
            .unwrap_or(0)
    };
    let new_meta = CinemaPlaybackMeta {
        media_type: String::from("serie"),
        item_id: detail.summary.id,
        title: detail.summary.display_title(),
        episode_title: ep_label,
        season_idx: Some(next_se),
        episode_idx: Some(next_ep),
        quality_label: link.quality.clone(),
        is_trailer: false,
    };

    let new_state = PlaybackState {
        path: playable_url,
        title: panel_title.clone(),
        duration: dur_secs,
        size_str: link.quality.clone(),
        started_at: Instant::now(),
        start_unix: now_unix_f64(),
        offset: 0,
        panel_msg_id: None,
        panel_collapsed: false,
        panel_heading: heading.clone(),
        panel_source_label: String::from("منبع"),
        panel_source_value: source_val.clone(),
        panel_requester_html: requester_html.to_string(),
        helper_id: active_hid,
        is_muted: false,
        is_paused: false,
        volume: 100,
        speed: 1.0,
        is_looping: false,
        requester_id,
        run_id: new_run_id,
        has_video: effective_video,
        download_url: Some(link.url.clone()),
        telegram_source: None,
        legacy_file_id: None,
        platform_label: String::from("سینما"),
        suppress_end_until: now_unix_f64() + 1.5,
        cinema_meta: Some(new_meta),
        video_permit: next_permit,
    };
    state.current_playing.write().await.insert(chat_id, new_state);

    let rows = player_rows(
        chat_id,
        dur_secs,
        0,
        false,
        100,
        false,
        false,
        0,
        dur_secs >= 3600,
    );
    if let Some(pid) = send_player_panel(
        state,
        chat_id,
        ReplyTarget::none(),
        &heading,
        &panel_title,
        "منبع",
        &source_val,
        requester_html,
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
    true
}

struct PlayableSelection {
    candidates: Vec<CinemaSourceLink>,
    panel_title: String,
    ep_label: Option<String>,
    duration_secs: i64,
    next_ep_hint: Option<String>,
}

async fn select_working_stream(
    state: &Arc<AppState>,
    candidates: &[CinemaSourceLink],
) -> Option<(CinemaSourceLink, String, tgcalls::ProbeSummary)> {
    for cand in candidates.iter().take(3) {
        let sig_opt = (!cand.stream_sig.is_empty()).then_some(cand.stream_sig.as_str());
        let playable = cinema::prepare_cinema_playback_url(state, &cand.url, sig_opt).await;
        let probed = tgcalls::probe_source(&playable).await;
        if probed.has_audio || probed.has_video {
            return Some((cand.clone(), playable, probed));
        }
    }
    None
}

fn prioritize_links(links: &[CinemaSourceLink], link_idx: usize) -> Vec<CinemaSourceLink> {
    if links.is_empty() {
        return Vec::new();
    }
    let chosen = if link_idx < links.len() { link_idx } else { 0 };
    let mut out = Vec::with_capacity(links.len().min(3));
    out.push(links[chosen].clone());
    for (idx, item) in links.iter().enumerate() {
        if idx != chosen {
            out.push(item.clone());
            if out.len() >= 3 {
                break;
            }
        }
    }
    out
}

fn resolve_playable_candidates(
    detail: &CinemaDetail,
    season_idx: Option<usize>,
    episode_idx: Option<usize>,
    link_idx: usize,
    is_trailer: bool,
) -> Option<PlayableSelection> {
    if is_trailer {
        let tr = detail.trailer.as_ref()?;
        let title = format!("تیزر: {}", detail.summary.display_title());
        return Some(PlayableSelection {
            candidates: vec![tr.clone()],
            panel_title: title,
            ep_label: Some(String::from("تیزر")),
            duration_secs: 120,
            next_ep_hint: None,
        });
    }

    if detail.summary.is_series() {
        let si = season_idx.unwrap_or(0);
        let ei = episode_idx.unwrap_or(0);
        let season = detail.seasons.get(si)?;
        let ep = season.episodes.get(ei)?;
        let candidates = prioritize_links(&ep.links, link_idx);
        if candidates.is_empty() {
            return None;
        }
        let ep_label = format!("{} - {}", season.title, ep.title);
        let panel_title = format!("{} | {ep_label}", detail.summary.display_title());
        let dur = if ep.duration_secs > 0 {
            ep.duration_secs
        } else {
            detail.summary.duration_secs
        };
        let has_next = season.episodes.get(ei + 1).is_some()
            || detail
                .seasons
                .get(si + 1)
                .is_some_and(|s| !s.episodes.is_empty());
        let hint = has_next.then(|| String::from("پخش خودکار بعدی فعال"));
        return Some(PlayableSelection {
            candidates,
            panel_title,
            ep_label: Some(ep_label),
            duration_secs: dur,
            next_ep_hint: hint,
        });
    }

    let candidates = prioritize_links(&detail.sources, link_idx);
    if candidates.is_empty() {
        return None;
    }
    let panel_title = match detail.summary.year {
        Some(y) => format!("{} ({y})", detail.summary.display_title()),
        None => detail.summary.display_title(),
    };
    Some(PlayableSelection {
        candidates,
        panel_title,
        ep_label: None,
        duration_secs: detail.summary.duration_secs,
        next_ep_hint: None,
    })
}

fn build_cinema_hub_card(uid: i64, is_group: bool, group: &GroupDoc) -> (String, Vec<Vec<Btn>>) {
    let video = tag(emoji::VIDEO);
    let policy_text = cinema::summarize_access_mode(group.effective_cinema_access_mode());
    let quality_text = cinema::summarize_quality_pref(group.effective_cinema_quality_pref());
    let group_status = if !is_group {
        "پیشنمایش خصوصی (برای پخش زنده داخل گروه نصب شده بفرستید)".to_string()
    } else if group.cinema_enabled {
        format!(
            "فعال • <b>{}</b> • کیفیت: <code>{}</code>",
            escape_html(policy_text),
            escape_html(quality_text)
        )
    } else {
        String::from("غیرفعال در این گروه (فقط ادمین ها تنظیمات را تغییر می دهند)")
    };

    let html = format!(
        r#"<h3>{video} مرکز سینما و پخش فیلم موورا</h3>
<p>نام فیلم یا سریال را جلوی دستور بنویسید یا از فهرست زیر انتخاب کنید:</p>
<table bordered compact>
<tr><th>جستجوی فیلم</th><td><code>فیلم اینسپشن</code></td></tr>
<tr><th>جستجوی سریال</th><td><code>سریال بریکینگ بد</code></td></tr>
<tr><th>ادامه تماشا</th><td><code>ادامه تماشا</code></td></tr>
<tr><th>وضعیت فعلی</th><td>{group_status}</td></tr>
</table>
<footer>تماشای همزمان فیلم و سریال همراه کاور، مشخصات کامل، تیزر و انتخاب کیفیت در ویس چت</footer>"#
    );

    let mut rows = vec![
        vec![
            Btn::cb_icon(emoji::STAR, "برترین IMDb", format!("cin:b:{uid}:i:m:1")),
            Btn::cb_icon(emoji::TV, "سریال های برتر", format!("cin:b:{uid}:i:s:1")),
        ],
        vec![
            Btn::cb_icon(emoji::SPARKLES, "تازه ترین فیلم ها", format!("cin:b:{uid}:n:m:1")),
            Btn::cb_icon(emoji::FAST_FORWARD, "تازه ترین سریال ها", format!("cin:b:{uid}:n:s:1")),
        ],
        vec![Btn::cb_icon(emoji::FOLDER, "دسته بندی ژانرها", format!("cin:g:{uid}:1"))],
    ];
    if is_group {
        rows.push(vec![
            Btn::cb_icon(emoji::PIN, "ادامه تماشا", format!("cin:bm:{uid}")),
            Btn::cb_icon(emoji::GEAR, "تنظیمات دسترسی", "cin:cfg"),
        ]);
    }
    rows.push(vec![Btn::cb_icon(emoji::CLOSE, "بستن", format!("cin:x:{uid}"))]);
    (html, rows)
}

fn build_genres_card(genres: &[CinemaGenre], uid: i64, page: usize) -> (String, Vec<Vec<Btn>>) {
    let total_pages = genres.len().div_ceil(GENRES_PER_PAGE).max(1);
    let safe_page = page.clamp(1, total_pages);
    let start = (safe_page - 1) * GENRES_PER_PAGE;
    let slice = &genres[start..(start + GENRES_PER_PAGE).min(genres.len())];

    let mut rows = Vec::new();
    for chunk in slice.chunks(3) {
        let mut r = Vec::new();
        for g in chunk {
            r.push(Btn::cb_icon(
                emoji::MASK,
                truncate_chars(&g.title, 18),
                format!("cin:gn:{uid}:{}:1", g.id),
            ));
        }
        rows.push(r);
    }
    let mut nav = Vec::new();
    if safe_page > 1 {
        nav.push(Btn::cb_icon(
            emoji::LEFT,
            "صفحه قبل",
            format!("cin:g:{uid}:{}", safe_page - 1),
        ));
    }
    if safe_page < total_pages {
        nav.push(Btn::cb_icon(
            emoji::RIGHT,
            "صفحه بعد",
            format!("cin:g:{uid}:{}", safe_page + 1),
        ));
    }
    if !nav.is_empty() {
        rows.push(nav);
    }
    rows.push(vec![
        Btn::cb_icon(emoji::BACK, "مرکز سینما", format!("cin:hub:{uid}")),
        Btn::cb_icon(emoji::CLOSE, "بستن", format!("cin:x:{uid}")),
    ]);

    let html = format!(
        "<h4>{} ژانرهای سینما (صفحه {safe_page} از {total_pages})</h4><p>ژانر دلخواه خود را برای مشاهده برترین عناوین انتخاب کنید:</p>",
        tag(emoji::FOLDER)
    );
    (html, rows)
}

fn format_carousel_html(
    cache: &CinemaSearchCache,
    item: &CinemaSummary,
    idx: usize,
    total: usize,
    with_thumb: bool,
) -> String {
    let media_block = if with_thumb {
        "<figure><img src=\"tg://photo?id=thumb\"/></figure>"
    } else {
        ""
    };
    let search_tag = tag(emoji::SEARCH);
    let kind_badge = if item.is_series() {
        format!("{} سریال", tag(emoji::TV))
    } else {
        format!("{} فیلم", tag(emoji::CAMERA))
    };
    let star_tag = tag(emoji::STAR);
    let year_str = item.year.map(|y| y.to_string()).unwrap_or_else(|| String::from("نامشخص"));
    let imdb_str = if item.imdb > 0.0 {
        format!("{:.1} / 10", item.imdb)
    } else {
        String::from("—")
    };
    let genres_str = if item.genres.is_empty() {
        String::from("نامشخص")
    } else {
        item.genres.iter().take(4).cloned().collect::<Vec<_>>().join("، ")
    };
    let dur_str = if !item.duration_text.is_empty() {
        item.duration_text.as_str()
    } else if item.duration_secs > 0 {
        "ثبت شده"
    } else {
        "—"
    };

    format!(
        r#"{media_block}<h4>{search_tag} {kind_badge} • نتیجه {} از {total}</h4>
<table bordered compact>
<tr><th>عنوان</th><td><b>{}</b></td></tr>
<tr><th>سال / IMDb</th><td><code>{year_str}</code> • {star_tag} <b>{imdb_str}</b></td></tr>
<tr><th>ژانر</th><td>{}</td></tr>
<tr><th>مدت زمان</th><td>{}</td></tr>
</table>
<footer>جستجو: {} • برای مشاهده توضیحات، تیزر و کیفیت ها دکمه زیر را بزنید</footer>"#,
        idx + 1,
        escape_html(&item.display_title()),
        escape_html(&genres_str),
        escape_html(dur_str),
        escape_html(&cache.query_label),
    )
}

fn build_carousel_buttons(sid: &str, idx: usize, cache: &CinemaSearchCache) -> Vec<Vec<Btn>> {
    let mut rows = vec![vec![Btn::cb_icon(
        emoji::PLAY,
        "مشاهده جزئیات و پخش",
        format!("cin:o:{sid}:{idx}"),
    )]];

    let mut nav = Vec::new();
    if cache.items.len() > 1 {
        nav.push(Btn::cb_icon(emoji::LEFT, "قبلی", format!("cin:nav:{sid}:p")));
    }
    nav.push(Btn::cb_icon(
        emoji::CLOSE,
        "بستن",
        format!("cin:x:{}", cache.requester),
    ));
    if cache.items.len() > 1 {
        nav.push(Btn::cb_icon(emoji::RIGHT, "بعدی", format!("cin:nav:{sid}:n")));
    }
    rows.push(nav);

    if cache.mode_tag == "browse" || cache.mode_tag == "genre" {
        let mut pg_row = Vec::new();
        if cache.page > 1 {
            let cb = match cache.genre_id {
                Some(gid) => format!("cin:gn:{}:{gid}:{}", cache.requester, cache.page - 1),
                None => format!(
                    "cin:b:{}:{}:{}:{}",
                    cache.requester,
                    cache.sort_code,
                    cache.type_code,
                    cache.page - 1
                ),
            };
            pg_row.push(Btn::cb_icon(emoji::LEFT, "صفحه قبل", cb));
        }
        if cache.page < 3 && cache.items.len() >= 10 {
            let cb = match cache.genre_id {
                Some(gid) => format!("cin:gn:{}:{gid}:{}", cache.requester, cache.page + 1),
                None => format!(
                    "cin:b:{}:{}:{}:{}",
                    cache.requester,
                    cache.sort_code,
                    cache.type_code,
                    cache.page + 1
                ),
            };
            pg_row.push(Btn::cb_icon(emoji::RIGHT, "صفحه بعد", cb));
        }
        if !pg_row.is_empty() {
            rows.push(pg_row);
        }
    }
    rows
}

#[allow(clippy::too_many_arguments)]
fn build_detail_card(
    detail: &CinemaDetail,
    group: &GroupDoc,
    season_idx: usize,
    ep_page: usize,
    from_sid: Option<&str>,
    is_group: bool,
    cached_tg: bool,
) -> (String, Vec<Vec<Btn>>) {
    let dk = detail.cache_key();
    let video = tag(emoji::VIDEO);
    let kind_lbl = if detail.summary.is_series() {
        format!("{} سریال", tag(emoji::TV))
    } else {
        format!("{} فیلم سینمایی", tag(emoji::CAMERA))
    };
    let year = detail
        .summary
        .year
        .map(|y| y.to_string())
        .unwrap_or_else(|| String::from("—"));
    let imdb = if detail.summary.imdb > 0.0 {
        format!("{} {:.1}", tag(emoji::STAR), detail.summary.imdb)
    } else {
        String::from("—")
    };
    let dur = if detail.summary.duration_secs > 0 {
        format_hhmmss(detail.summary.duration_secs)
    } else if !detail.summary.duration_text.is_empty() {
        detail.summary.duration_text.clone()
    } else {
        String::from("—")
    };
    let genres = if detail.summary.genres.is_empty() {
        String::from("—")
    } else {
        detail.summary.genres.iter().take(4).cloned().collect::<Vec<_>>().join("، ")
    };
    let country = if detail.summary.countries.is_empty() {
        String::from("—")
    } else {
        detail.summary.countries.iter().take(2).cloned().collect::<Vec<_>>().join("، ")
    };
    let cast_str = if detail.cast.is_empty() {
        String::new()
    } else {
        let names = detail
            .cast
            .iter()
            .take(4)
            .map(|c| escape_html(&c.name))
            .collect::<Vec<_>>()
            .join("، ");
        format!("<tr><th>بازیگران</th><td>{names}</td></tr>")
    };
    let story_block = if detail.description.is_empty() {
        String::new()
    } else {
        let short = truncate_chars(&detail.description, 220);
        format!(
            "<blockquote expandable><b>خلاصه داستان:</b> {}</blockquote>",
            escape_html(short)
        )
    };

    let bkey = cinema::bookmark_key(&detail.summary.media_type, detail.summary.id, None, None);
    let movie_bm = group.cinema_bookmarks.iter().find(|b| b.key == bkey);
    let bm_note = movie_bm
        .map(|b| {
            format!(
                "<tr><th>ادامه تماشا</th><td><code>{}</code> ({})</td></tr>",
                format_hhmmss(b.position_sec),
                escape_html(&b.quality_label)
            )
        })
        .unwrap_or_default();

    let mut rows: Vec<Vec<Btn>> = Vec::new();
    let mut footer_note = String::from("کیفیت مورد نظر را برای پخش زنده در ویس چت انتخاب کنید");

    if detail.summary.is_series() {
        if !detail.seasons_enabled || detail.seasons.is_empty() {
            footer_note = String::from("فصل و قسمت های این سریال در منبع ثبت نشده اند");
        } else {
            let safe_se = season_idx.min(detail.seasons.len() - 1);
            let season = &detail.seasons[safe_se];
            let mut se_row = Vec::new();
            for (i, s) in detail.seasons.iter().take(4).enumerate() {
                se_row.push(Btn::cb_icon(
                    if i == safe_se { emoji::TARGET } else { emoji::FOLDER },
                    truncate_chars(&s.title, 14),
                    format!("cin:se:{dk}:{i}:1"),
                ));
            }
            if !se_row.is_empty() {
                rows.push(se_row);
            }
            if detail.seasons.len() > 4 {
                let mut se_row2 = Vec::new();
                for (i, s) in detail.seasons.iter().enumerate().skip(4).take(4) {
                    se_row2.push(Btn::cb_icon(
                        if i == safe_se { emoji::TARGET } else { emoji::FOLDER },
                        truncate_chars(&s.title, 14),
                        format!("cin:se:{dk}:{i}:1"),
                    ));
                }
                if !se_row2.is_empty() {
                    rows.push(se_row2);
                }
            }

            let total_ep_pages = season.episodes.len().div_ceil(EPISODES_PER_PAGE).max(1);
            let safe_pg = ep_page.clamp(1, total_ep_pages);
            let start = (safe_pg - 1) * EPISODES_PER_PAGE;
            let ep_slice = &season.episodes[start..(start + EPISODES_PER_PAGE).min(season.episodes.len())];
            for chunk in ep_slice.chunks(2) {
                let mut erow = Vec::new();
                for ep in chunk {
                    if let Some(real_idx) = season.episodes.iter().position(|x| x.id == ep.id) {
                        let e_bkey = cinema::bookmark_key("serie", detail.summary.id, Some(safe_se), Some(real_idx));
                        let bookmarked = group.cinema_bookmarks.iter().any(|b| b.key == e_bkey);
                        erow.push(Btn::cb_icon(
                            if bookmarked { emoji::TAG } else { emoji::PLAY },
                            truncate_chars(&ep.title, 18),
                            format!("cin:ep:{dk}:{safe_se}:{real_idx}"),
                        ));
                    }
                }
                if !erow.is_empty() {
                    rows.push(erow);
                }
            }

            if total_ep_pages > 1 {
                let mut pg_row = Vec::new();
                if safe_pg > 1 {
                    pg_row.push(Btn::cb_icon(
                        emoji::LEFT,
                        "قسمت های قبل",
                        format!("cin:se:{dk}:{safe_se}:{}", safe_pg - 1),
                    ));
                }
                if safe_pg < total_ep_pages {
                    pg_row.push(Btn::cb_icon(
                        emoji::RIGHT,
                        "قسمت های بعد",
                        format!("cin:se:{dk}:{safe_se}:{}", safe_pg + 1),
                    ));
                }
                if !pg_row.is_empty() {
                    rows.push(pg_row);
                }
            }
            footer_note = format!("قسمت مورد نظر از «{}» را انتخاب کنید", season.title);
        }
    } else if !detail.links_enabled || detail.sources.is_empty() {
        footer_note = String::from("لینک پخش این فیلم در منبع موقتا غیرفعال است");
    } else {
        if let Some(bm) = movie_bm
            && is_group
        {
            rows.push(vec![Btn::cb_icon(
                emoji::FAST_FORWARD,
                format!("ادامه از {}", format_hhmmss(bm.position_sec)),
                format!("cin:pl:{dk}:0:0:0:1"),
            )]);
        }
        if is_group {
            for chunk in detail.sources.iter().take(6).enumerate().collect::<Vec<_>>().chunks(2) {
                let r = chunk
                    .iter()
                    .map(|(idx, link)| {
                        Btn::cb_icon(
                            if *idx == 0 { emoji::STAR_GLOW } else { emoji::PLAY },
                            truncate_chars(&link.quality, 18),
                            format!("cin:pl:{dk}:0:0:{idx}:0"),
                        )
                    })
                    .collect();
                rows.push(r);
            }
            rows.push(vec![Btn::cb_icon(
                emoji::MUSIC,
                "پخش صوتی فیلم (کم‌مصرف)",
                format!("cin:au:{dk}:0:0:0:0"),
            )]);
        } else {
            footer_note = String::from("برای دریافت فایل ویدیویی داخل تلگرام دکمه زیر را بزنید");
        }
        let tg_lbl = if cached_tg {
            "دریافت ویدیو در تلگرام (آماده)"
        } else {
            "ارسال ویدیو داخل تلگرام"
        };
        rows.push(vec![Btn::cb_icon(
            emoji::INBOX,
            tg_lbl,
            format!("cin:tg:{dk}:0:0:0"),
        )]);
    }

    if let Some(ref _tr) = detail.trailer
        && is_group
    {
        rows.push(vec![Btn::cb_icon(
            emoji::VIDEO,
            "پخش تیزر (تریلر)",
            format!("cin:tr:{dk}"),
        )]);
    }

    let mut tail = Vec::new();
    if let Some(sid) = from_sid {
        tail.push(Btn::cb_icon(emoji::BACK, "نتایج قبلی", format!("cin:bk:{sid}")));
    }
    tail.push(Btn::cb_icon(emoji::CLOSE, "بستن", "cin:x:0"));
    rows.push(tail);

    let html = format!(
        r#"<h3>{video} {}</h3>
<table bordered compact>
<tr><th>نوع / سال</th><td>{kind_lbl} • <code>{year}</code></td></tr>
<tr><th>امتیاز / زمان</th><td>{imdb} • <code>{dur}</code></td></tr>
<tr><th>ژانر</th><td>{}</td></tr>
<tr><th>کشور</th><td>{}</td></tr>
{cast_str}{bm_note}
</table>
{story_block}
<footer>{}</footer>"#,
        escape_html(&detail.summary.display_title()),
        escape_html(&genres),
        escape_html(&country),
        escape_html(&footer_note),
    );
    (html, rows)
}

#[allow(clippy::too_many_arguments)]
fn build_episode_card(
    detail: &CinemaDetail,
    season: &cinema::CinemaSeason,
    episode: &CinemaEpisode,
    se_idx: usize,
    ep_idx: usize,
    group: &GroupDoc,
    is_group: bool,
    cached_tg: bool,
) -> (String, Vec<Vec<Btn>>) {
    let dk = detail.cache_key();
    let tv = tag(emoji::TV);
    let dur = if episode.duration_secs > 0 {
        format_hhmmss(episode.duration_secs)
    } else if !episode.duration_text.is_empty() {
        episode.duration_text.clone()
    } else {
        String::from("—")
    };
    let story = if episode.description.is_empty() {
        String::new()
    } else {
        format!(
            "<blockquote expandable>{}</blockquote>",
            escape_html(truncate_chars(&episode.description, 220))
        )
    };

    let bkey = cinema::bookmark_key("serie", detail.summary.id, Some(se_idx), Some(ep_idx));
    let ep_bm = group.cinema_bookmarks.iter().find(|b| b.key == bkey);

    let mut rows: Vec<Vec<Btn>> = Vec::new();
    if let Some(bm) = ep_bm && is_group {
        rows.push(vec![Btn::cb_icon(
            emoji::FAST_FORWARD,
            format!("ادامه از {}", format_hhmmss(bm.position_sec)),
            format!("cin:pl:{dk}:{se_idx}:{ep_idx}:0:1"),
        )]);
    }

    if is_group {
        for chunk in episode.links.iter().take(6).enumerate().collect::<Vec<_>>().chunks(2) {
            let r = chunk
                .iter()
                .map(|(lidx, link)| {
                    Btn::cb_icon(
                        if *lidx == 0 { emoji::STAR_GLOW } else { emoji::PLAY },
                        truncate_chars(&link.quality, 18),
                        format!("cin:pl:{dk}:{se_idx}:{ep_idx}:{lidx}:0"),
                    )
                })
                .collect();
            rows.push(r);
        }
        rows.push(vec![Btn::cb_icon(
            emoji::MUSIC,
            "پخش صوتی قسمت (کم‌مصرف)",
            format!("cin:au:{dk}:{se_idx}:{ep_idx}:0:0"),
        )]);
    }

    if !episode.links.is_empty() {
        let tg_lbl = if cached_tg {
            "دریافت ویدیو در تلگرام (آماده)"
        } else {
            "ارسال ویدیو داخل تلگرام"
        };
        rows.push(vec![Btn::cb_icon(
            emoji::INBOX,
            tg_lbl,
            format!("cin:tg:{dk}:{se_idx}:{ep_idx}:0"),
        )]);
    }

    let mut nav = vec![Btn::cb_icon(
        emoji::BACK,
        "لیست قسمت ها",
        format!("cin:se:{dk}:{se_idx}:{}", ep_idx / EPISODES_PER_PAGE + 1),
    )];
    if ep_idx + 1 < season.episodes.len() {
        nav.push(Btn::cb_icon(
            emoji::RIGHT,
            "قسمت بعد",
            format!("cin:ep:{dk}:{se_idx}:{}", ep_idx + 1),
        ));
    }
    nav.push(Btn::cb_icon(emoji::CLOSE, "بستن", "cin:x:0"));
    rows.push(nav);

    let auto_lbl = if group.cinema_auto_next {
        "فعال (بعد از اتمام، قسمت بعدی خودکار پخش می شود)"
    } else {
        "غیرفعال"
    };
    let html = format!(
        r#"<h4>{tv} {}</h4>
<table bordered compact>
<tr><th>فصل و قسمت</th><td><b>{} • {}</b></td></tr>
<tr><th>مدت زمان</th><td><code>{dur}</code></td></tr>
<tr><th>پخش خودکار</th><td>{auto_lbl}</td></tr>
</table>
{story}
<footer>کیفیت مورد نظر را برای پخش یا دانلود انتخاب کنید</footer>"#,
        escape_html(&detail.summary.display_title()),
        escape_html(&season.title),
        escape_html(&episode.title),
    );
    (html, rows)
}

fn build_group_settings_card(group: &GroupDoc) -> (String, Vec<Vec<Btn>>) {
    let gear = tag(emoji::GEAR);
    let en_txt = if group.cinema_enabled {
        format!("{} فعال", tag(emoji::CHECK))
    } else {
        format!("{} غیرفعال", tag(emoji::CLOSE))
    };
    let acc_txt = cinema::summarize_access_mode(group.effective_cinema_access_mode());
    let ql_txt = cinema::summarize_quality_pref(group.effective_cinema_quality_pref());
    let an_txt = if group.cinema_auto_next {
        format!("{} روشن", tag(emoji::CHECK))
    } else {
        format!("{} خاموش", tag(emoji::CLOSE))
    };

    let html = format!(
        r#"<h3>{gear} تنظیمات دسترسی و پخش سینما</h3>
<table bordered striped compact>
<tr><th>قابلیت</th><th>وضعیت فعلی</th></tr>
<tr><td><b>سیستم فیلم و سریال</b></td><td>{en_txt}</td></tr>
<tr><td><b>سطح دسترسی اعضا</b></td><td><b>{}</b></td></tr>
<tr><td><b>اولویت کیفیت ویس چت</b></td><td>{}</td></tr>
<tr><td><b>پخش خودکار قسمت بعدی</b></td><td>{an_txt}</td></tr>
</table>
<footer>همه ویدیوها و پخش ها 100% داخل تلگرام انجام می شود. در حالت «همه اعضا» کنترل مکث و توقف فقط برای درخواست کننده و مدیران قفل می ماند.</footer>"#,
        escape_html(acc_txt),
        escape_html(ql_txt),
    );

    let rows = vec![
        vec![Btn::cb_icon(
            if group.cinema_enabled {
                emoji::CHECK
            } else {
                emoji::CLOSE
            },
            format!("وضعیت سینما: {en_txt}"),
            "cin:cf:en",
        )],
        vec![Btn::cb_icon(
            emoji::SHIELD,
            format!("دسترسی: {}", truncate_chars(acc_txt, 26)),
            "cin:cf:acc",
        )],
        vec![Btn::cb_icon(
            emoji::MIXER,
            format!("کیفیت: {}", truncate_chars(ql_txt, 24)),
            "cin:cf:ql",
        )],
        vec![Btn::cb_icon(
            emoji::FAST_FORWARD,
            format!("قسمت بعدی خودکار: {an_txt}"),
            "cin:cf:an",
        )],
        vec![
            Btn::cb_icon(emoji::PIN, "ادامه تماشا", "cin:bm:0"),
            Btn::cb_icon(emoji::CLOSE, "بستن", "cin:x:0"),
        ],
    ];
    (html, rows)
}

fn build_bookmarks_card(group: &GroupDoc, uid: i64, is_admin: bool) -> (String, Vec<Vec<Btn>>) {
    let pin = tag(emoji::PIN);
    if group.cinema_bookmarks.is_empty() {
        let html = format!(
            "<h4>{pin} لیست ادامه تماشا خالی است</h4><p>وقتی وسط فیلم یا سریالی پخش را متوقف کنید، دقیقه فعلی اینجا ذخیره می شود تا بعدا از همان لحظه ادامه دهید.</p>"
        );
        let rows = vec![vec![
            Btn::cb_icon(emoji::VIDEO, "مرکز سینما", format!("cin:hub:{uid}")),
            Btn::cb_icon(emoji::CLOSE, "بستن", format!("cin:x:{uid}")),
        ]];
        return (html, rows);
    }

    let mut list_html = String::new();
    let mut rows = Vec::new();
    for bm in group.cinema_bookmarks.iter().take(6) {
        let ep = bm
            .episode_label
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(|e| format!(" ({})", escape_html(e)))
            .unwrap_or_default();
        let pos = format_hhmmss(bm.position_sec);
        let dur = if bm.duration_sec > 0 {
            format!(" / {}", format_hhmmss(bm.duration_sec))
        } else {
            String::new()
        };
        list_html.push_str(&format!(
            "<li><b>{}</b>{ep} — <code>{pos}{dur}</code></li>",
            escape_html(&bm.title),
        ));
        if let Some((prefix, id)) = parse_bookmark_target(&bm.key) {
            rows.push(vec![Btn::cb_icon(
                emoji::PLAY,
                format!("{} ({pos})", truncate_chars(&bm.title, 22)),
                format!("cin:dt:{prefix}{id}"),
            )]);
        }
    }

    let mut foot_row = vec![Btn::cb_icon(
        emoji::VIDEO,
        "مرکز سینما",
        format!("cin:hub:{uid}"),
    )];
    if is_admin {
        foot_row.push(Btn::cb_icon(emoji::TRASH, "پاکسازی همه", "cin:bmclr"));
    }
    foot_row.push(Btn::cb_icon(emoji::CLOSE, "بستن", format!("cin:x:{uid}")));
    rows.push(foot_row);

    let html = format!(
        "<h4>{pin} ادامه تماشای فیلم و سریال در گروه</h4><ol>{list_html}</ol><footer>برای بازگشت دقیق به هر عنوان روی آن کلیک کنید</footer>"
    );
    (html, rows)
}

fn parse_bookmark_target(key: &str) -> Option<(char, i64)> {
    let mut parts = key.split(':');
    let prefix = parts.next()?.chars().next()?;
    let id = parts.next()?.parse::<i64>().ok()?;
    (matches!(prefix, 'm' | 's') && id > 0).then_some((prefix, id))
}

fn short_id() -> String {
    uuid::Uuid::new_v4().to_string()[..8].to_string()
}

async fn report_cinema_cb_error(
    state: &Arc<AppState>,
    query: &CallbackQuery,
    chat_id: i64,
    msg_id: i32,
    uid: i64,
    err_text: &str,
) {
    answer_callback(
        state,
        query,
        Some(truncate_chars(err_text, 180)),
        true,
    )
    .await;
    let html = format!(
        "<h4>{} خطا در دریافت اطلاعات سینما</h4><p>{}</p>",
        tag(emoji::WARN),
        escape_html(err_text)
    );
    let rows = vec![vec![
        Btn::cb_icon(emoji::BACK, "مرکز سینما", format!("cin:hub:{uid}")),
        Btn::cb_icon(emoji::CLOSE, "بستن", format!("cin:x:{uid}")),
    ]];
    if msg_id != 0 {
        safe_edit_rich(state, chat_id, msg_id, html, Some(&rows), true).await;
    } else {
        safe_send_rich(state, chat_id, html, Some(&rows)).await;
    }
}

#[allow(clippy::too_many_arguments)]
async fn handle_telegram_video_delivery(
    state: &Arc<AppState>,
    query: &CallbackQuery,
    chat_id: i64,
    uid: i64,
    media_type: &str,
    item_id: i64,
    season_idx: Option<usize>,
    episode_idx: Option<usize>,
    link_idx: usize,
) {
    if !ensure_module_enabled(state).await {
        answer_callback(state, query, Some("⚠️ بخش سینما توسط مالک ربات غیرفعال است."), true).await;
        return;
    }

    let is_group = chat_id < 0;
    let group = if is_group {
        state.db.get_group(chat_id).await.ok().flatten().unwrap_or_default()
    } else {
        GroupDoc::default()
    };
    if is_group {
        let is_admin = has_group_player_permission(state, chat_id, uid, false).await;
        if !group.cinema_enabled && !is_admin {
            answer_callback(state, query, Some("🔒 سینما در این گروه غیرفعال است."), true).await;
            return;
        }
        if group.effective_cinema_access_mode() == "admins" && !is_admin {
            answer_callback(state, query, Some("⛔ در این گروه فقط مدیران مجاز هستند."), true).await;
            return;
        }
    }

    let pref = if group.effective_cinema_quality_pref() == "dubbed" {
        "dubbed"
    } else {
        "balanced"
    };
    let Ok(detail) = cinema::fetch_detail(state, media_type, item_id, pref).await else {
        answer_callback(state, query, Some("❌ دریافت اطلاعات از سرور ناموفق بود."), true).await;
        return;
    };
    let Some(sel) = resolve_playable_candidates(&detail, season_idx, episode_idx, link_idx, false)
    else {
        answer_callback(state, query, Some("❌ نسخه ویدیویی برای ارسال یافت نشد."), true).await;
        return;
    };

    let se_num = season_idx.map(|s| s + 1).unwrap_or(0);
    let ep_num = episode_idx.map(|e| e + 1).unwrap_or(0);

    // 1) Fast path: copy already-cached Telegram message in <1s with 0% CPU and 0 bandwidth.
    if link_idx == 0
        && let Ok(Some(cached)) = state
            .db
            .find_cinema_cache_for_item(&detail.summary.media_type, detail.summary.id, se_num, ep_num)
            .await
    {
        answer_callback(state, query, Some("⚡ در حال ارسال فوری از آرشیو تلگرام…"), false).await;
        if copy_cached_telegram_message(state, chat_id, cached.source_chat_id, cached.source_msg_id)
            .await
            .is_ok()
        {
            return;
        }
        let _ = state.db.delete_cinema_cache(&cached.key).await;
    }

    answer_callback(state, query, Some("📥 در حال بررسی حجم و آماده‌سازی فایل…"), false).await;
    let status_html = format!(
        "<h4>{} در حال آماده‌سازی ارسال ویدیو در تلگرام…</h4><p><b>{}</b><br/>اگر این عنوان قبلاً کش شده باشد فوری ارسال می‌شود، در غیر این صورت دریافت و با قابلیت استریم آپلود می‌گردد.</p>",
        tag(emoji::INBOX),
        escape_html(&sel.panel_title),
    );
    let Some(status_msg_id) =
        safe_reply_rich(state, chat_id, ReplyTarget::none(), status_html, None).await
    else {
        return;
    };

    // 2) Pick a candidate within Telegram's 1950 MB upload cap.
    let mut chosen_opt: Option<(CinemaSourceLink, String)> = None;
    for cand in &sel.candidates {
        let sig_opt = (!cand.stream_sig.is_empty()).then_some(cand.stream_sig.as_str());
        let playable = cinema::prepare_cinema_playback_url(state, &cand.url, sig_opt).await;
        if let Some(len) = cinema::probe_remote_content_length(&state.http, &playable).await
            && len > cinema::TELEGRAM_MAX_UPLOAD_BYTES
        {
            continue;
        }
        chosen_opt = Some((cand.clone(), playable));
        break;
    }

    let Some((chosen_link, playable_url)) = chosen_opt else {
        let dk = detail.cache_key();
        let fallback_rows = if is_group {
            vec![
                vec![Btn::cb_icon(
                    emoji::PLAY,
                    "پخش زنده داخل ویس چت",
                    format!(
                        "cin:pl:{dk}:{}:{}:0:0",
                        season_idx.unwrap_or(0),
                        episode_idx.unwrap_or(0)
                    ),
                )],
                vec![Btn::cb_icon(
                    emoji::MUSIC,
                    "پخش صوتی داخل ویس چت",
                    format!(
                        "cin:au:{dk}:{}:{}:0:0",
                        season_idx.unwrap_or(0),
                        episode_idx.unwrap_or(0)
                    ),
                )],
            ]
        } else {
            Vec::new()
        };
        delete_chat_messages(&state.bot, chat_id, &[status_msg_id]).await;
        safe_reply_rich(
            state,
            chat_id,
            ReplyTarget::none(),
            format!(
                "<h4>{} حجم فایل بالاتر از سقف تلگرام است</h4><p>نسخه‌های موجود برای <b>{}</b> بالای <b>۱۹۵۰ مگابایت</b> هستند و امکان آپلود مستقیم در تلگرام ندارند.</p>",
                tag(emoji::WARN),
                escape_html(&sel.panel_title),
            ),
            (!fallback_rows.is_empty()).then_some(fallback_rows.as_slice()),
        )
        .await;
        return;
    };

    let cache_key = cinema::cache_key_for_item(
        &detail.summary.media_type,
        detail.summary.id,
        se_num,
        ep_num,
        chosen_link.resolution,
        chosen_link.is_dubbed,
    );

    if let Ok(Some(cached)) = state.db.get_cinema_cache(&cache_key).await {
        if copy_cached_telegram_message(state, chat_id, cached.source_chat_id, cached.source_msg_id)
            .await
            .is_ok()
        {
            delete_chat_messages(&state.bot, chat_id, &[status_msg_id]).await;
            return;
        }
        let _ = state.db.delete_cinema_cache(&cache_key).await;
    }

    let delivered_direct = Arc::new(AtomicBool::new(false));
    let delivered_flag = delivered_direct.clone();
    let st = state.clone();
    let ck = cache_key.clone();
    let mtype = detail.summary.media_type.clone();
    let panel_title = sel.panel_title.clone();
    let quality_lbl = chosen_link.quality.clone();
    let res_val = chosen_link.resolution;
    let ext_hint = if chosen_link.format_type == "mkv" {
        "mkv"
    } else {
        "mp4"
    };
    let poster_url = detail.hero_image_url().map(str::to_string);
    let dur_hint = sel.duration_secs;

    let res = state
        .coalesce_cinema_cache(&cache_key, || async move {
            let _job_permit = st
                .media_job_semaphore
                .clone()
                .acquire_owned()
                .await
                .map_err(|_| String::from("صف دانلود بسته شد"))?;

            if let Ok(Some(hit)) = st.db.get_cinema_cache(&ck).await {
                return Ok(hit);
            }

            let _ = tokio::fs::create_dir_all(&st.config.downloads_dir).await;
            if let Some(avail) = cinema::available_disk_bytes(&st.config.downloads_dir).await
                && avail < cinema::MIN_DISK_HEADROOM_BYTES
            {
                return Err(String::from(
                    "فضای دیسک موقت سرور برای آپلود در این لحظه کافی نیست؛ لطفاً دقایقی بعد تلاش کنید.",
                ));
            }

            let uid_part = &uuid::Uuid::new_v4().to_string()[..8];
            let raw_path = st
                .config
                .downloads_dir
                .join(format!("tgcin_{item_id}_{uid_part}.{ext_hint}"));
            let remux_candidate = raw_path.with_extension("mp4");
            let thumb_path = st
                .config
                .downloads_dir
                .join(format!("tgcin_th_{item_id}_{uid_part}.jpg"));
            let _cleanup = TempFilesCleanup(vec![
                raw_path.clone(),
                remux_candidate,
                thumb_path.clone(),
            ]);

            let written = cinema::download_url_to_file_bounded(
                &st.http,
                &playable_url,
                &raw_path,
                cinema::TELEGRAM_MAX_UPLOAD_BYTES,
            )
            .await
            .map_err(|e| e.to_string())?;

            let (final_path, _remuxed) = remux_to_mp4_if_needed(raw_path).await;
            let (width, height, probed_dur) = probe_video_geometry(&final_path).await;
            let dur_secs = if probed_dur > 0 { probed_dur } else { dur_hint };
            let final_size = tokio::fs::metadata(&final_path)
                .await
                .map(|m| m.len())
                .unwrap_or(written);

            let thumb_uploaded =
                upload_optional_thumb(&st, poster_url.as_deref(), &thumb_path).await;

            let uploaded = st
                .bot
                .upload_file(&final_path)
                .await
                .map_err(|e| format!("خطا در آپلود به تلگرام: {e}"))?
                .duration(dur_secs.max(0) as f64)
                .dimensions(width, height);
            let media = uploaded.as_auto_media_with_thumbnail(thumb_uploaded.as_ref());

            let dur_str = if dur_secs > 0 {
                format_hhmmss(dur_secs)
            } else {
                String::from("نامشخص")
            };
            let caption = format!(
                "{} <b>{}</b>\n{} کیفیت: <code>{}</code> • {} <code>{}</code>\n{} <i>ارسال شده از آرشیو سینما ربات</i>",
                tag(emoji::CAMERA),
                escape_html(&panel_title),
                tag(emoji::VIDEO),
                escape_html(&quality_lbl),
                tag(emoji::CLOCK),
                dur_str,
                tag(emoji::TV),
            );
            let input = InputMessage::html(caption);
            let (upload_peer, sent, sent_directly) =
                send_media_to_archive_or_direct(&st, chat_id, media, &input).await?;
            if sent_directly {
                delivered_flag.store(true, AtomicOrdering::Release);
            }
            let doc = sent.document();
            let entry = CinemaCacheEntry {
                key: ck.clone(),
                media_type: mtype,
                item_id,
                season_num: se_num,
                episode_num: ep_num,
                resolution: res_val,
                source_chat_id: upload_peer,
                source_msg_id: sent.id(),
                doc_id: doc.as_ref().map(|d| d.id()).unwrap_or(0),
                access_hash: doc.as_ref().map(|d| d.access_hash()).unwrap_or(0),
                file_size: final_size as i64,
                duration_secs: dur_secs,
                width,
                height,
                quality_label: quality_lbl,
                title: panel_title,
                created_unix: now_unix_f64() as i64,
            };
            let _ = st.db.upsert_cinema_cache(&entry).await;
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
                let _ = state.db.delete_cinema_cache(&cache_key).await;
                delete_chat_messages(&state.bot, chat_id, &[status_msg_id]).await;
                safe_reply_rich(
                    state,
                    chat_id,
                    ReplyTarget::none(),
                    friendly_error(&e, "ارسال ویدیو در تلگرام"),
                    None,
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
                ReplyTarget::none(),
                format!(
                    "<h4>{} ارسال ناموفق بود</h4><p>{}</p>",
                    tag(emoji::WARN),
                    escape_html(&e)
                ),
                None,
            )
            .await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::markups::to_bot_api_reply_markup_json;

    #[test]
    fn parses_persian_and_english_cinema_commands() {
        assert_eq!(
            parse_cinema_search_command("فیلم"),
            Some((CommandKind::MovieOrAll, String::new()))
        );
        assert_eq!(
            parse_cinema_search_command("فیلم اوپنهایمر"),
            Some((CommandKind::MovieOrAll, String::from("اوپنهایمر")))
        );
        assert_eq!(
            parse_cinema_search_command("/movie Interstellar"),
            Some((CommandKind::MovieOrAll, String::from("Interstellar")))
        );
        assert_eq!(
            parse_cinema_search_command("/cinema@MyBot"),
            Some((CommandKind::MovieOrAll, String::new()))
        );
        assert_eq!(
            parse_cinema_search_command("سریال breaking bad"),
            Some((CommandKind::SerieOnly, String::from("breaking bad")))
        );
        assert_eq!(parse_cinema_search_command("پخش آهنگ"), None);
        assert!(CINEMA_SETTINGS_CMD_RE.is_match("تنظیمات سینما"));
        assert!(CINEMA_SETTINGS_CMD_RE.is_match("دسترسی سینما"));
        assert!(CINEMA_BOOKMARKS_CMD_RE.is_match("ادامه تماشا"));
    }

    #[test]
    fn cinema_callback_data_never_exceeds_64_bytes() {
        let mut group = GroupDoc::default();
        group.cinema_bookmarks.push(crate::db::CinemaBookmark {
            key: String::from("m:42"),
            title: String::from("Oppenheimer"),
            episode_label: None,
            quality_label: String::from("720p"),
            position_sec: 1200,
            duration_sec: 10800,
            updated_unix: 100,
        });
        let (_, hub_rows) = build_cinema_hub_card(9_999_999_999, true, &group);
        let (_, cfg_rows) = build_group_settings_card(&group);
        let (_, bm_rows) = build_bookmarks_card(&group, 9_999_999_999, true);
        let genres = vec![
            CinemaGenre {
                id: 123,
                title: String::from("اکشن"),
            },
            CinemaGenre {
                id: 456,
                title: String::from("علمی تخیلی"),
            },
        ];
        let (_, genre_rows) = build_genres_card(&genres, 9_999_999_999, 1);

        let sample_link = CinemaSourceLink {
            id: 1,
            quality: String::from("720 دوبله فارسی فوق‌العاده باکیفیت"),
            format_type: String::from("mp4"),
            url: String::from("https://cdn.example.com/movie.mp4"),
            is_trailer: false,
            is_dubbed: true,
            resolution: 720,
            stream_sig: String::new(),
        };
        let detail = CinemaDetail {
            summary: CinemaSummary {
                id: 987654,
                media_type: String::from("serie"),
                title: String::from("Breaking Bad"),
                persian_title: String::from("بریکینگ بد"),
                year: Some(2008),
                imdb: 9.5,
                rating: 9.3,
                duration_text: String::from("48"),
                duration_secs: 2880,
                classification: String::from("TV-MA"),
                image: String::new(),
                cover: String::new(),
                genres: vec![String::from("درام")],
                countries: vec![String::from("آمریکا")],
            },
            description: String::from("داستان سریال"),
            cast: vec![],
            links_enabled: true,
            seasons_enabled: true,
            sources: vec![],
            trailer: Some(sample_link.clone()),
            seasons: vec![cinema::CinemaSeason {
                id: 1,
                title: String::from("فصل اول"),
                episodes: vec![CinemaEpisode {
                    id: 99,
                    title: String::from("قسمت اول"),
                    description: String::new(),
                    duration_text: String::from("48"),
                    duration_secs: 2880,
                    links: vec![sample_link],
                }],
            }],
        };
        let (_, detail_rows) = build_detail_card(&detail, &group, 0, 1, Some("abcd1234"), true, false);
        let (_, ep_rows) = build_episode_card(
            &detail,
            &detail.seasons[0],
            &detail.seasons[0].episodes[0],
            0,
            0,
            &group,
            true,
            false,
        );

        for row_group in [hub_rows, cfg_rows, bm_rows, genre_rows, detail_rows, ep_rows] {
            let serialized = to_bot_api_reply_markup_json(&row_group);
            let inline = serialized["inline_keyboard"].as_array().unwrap();
            for row in inline {
                for btn in row.as_array().unwrap() {
                    if let Some(cb) = btn.get("callback_data").and_then(|v| v.as_str()) {
                        assert!(cb.len() <= 64, "callback_data too long: {cb}");
                    }
                    assert!(
                        btn.get("url").is_none(),
                        "Cinema cards must never expose direct external URL buttons: {btn}"
                    );
                }
            }
        }
    }

    #[test]
    fn cinema_cards_expose_zero_direct_urls_in_pv_and_groups() {
        let group = GroupDoc {
            cinema_allow_links: true,
            ..Default::default()
        };
        let sample_link = CinemaSourceLink {
            id: 1,
            quality: String::from("720p"),
            format_type: String::from("mp4"),
            url: String::from("https://secret-cdn.example.com/film.mp4"),
            is_trailer: false,
            is_dubbed: false,
            resolution: 720,
            stream_sig: String::new(),
        };
        let detail = CinemaDetail {
            summary: CinemaSummary {
                id: 123,
                media_type: String::from("movie"),
                title: String::from("Interstellar"),
                persian_title: String::from("بین ستاره ای"),
                year: Some(2014),
                imdb: 8.7,
                rating: 9.0,
                duration_text: String::from("169"),
                duration_secs: 10140,
                classification: String::from("PG-13"),
                image: String::new(),
                cover: String::new(),
                genres: vec![String::from("علمی تخیلی")],
                countries: vec![String::from("آمریکا")],
            },
            description: String::from("سفر فضایی"),
            cast: vec![],
            links_enabled: true,
            seasons_enabled: false,
            sources: vec![sample_link],
            trailer: None,
            seasons: vec![],
        };

        for is_group in [false, true] {
            for cached in [false, true] {
                let (html, rows) = build_detail_card(&detail, &group, 0, 1, None, is_group, cached);
                assert!(!html.contains("secret-cdn.example.com"));
                let serialized = to_bot_api_reply_markup_json(&rows);
                let inline = serialized["inline_keyboard"].as_array().unwrap();
                let mut found_tg_btn = false;
                for row in inline {
                    for btn in row.as_array().unwrap() {
                        assert!(btn.get("url").is_none(), "Direct URL button leaked: {btn}");
                        if btn
                            .get("callback_data")
                            .and_then(|v| v.as_str())
                            .is_some_and(|cb| cb.starts_with("cin:tg:"))
                        {
                            found_tg_btn = true;
                        }
                    }
                }
                assert!(found_tg_btn, "Telegram in-chat delivery button missing");
            }
        }
    }
}
