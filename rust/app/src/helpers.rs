use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use ferogram::filters::Dispatcher;
use ferogram::tl;
use ferogram::update::{CallbackQuery, IncomingMessage};
use ferogram::{Client, PasswordToken, SendCodeOutcome, ShutdownToken, SignInError};
use regex::Regex;
use tgcalls::{CallEvent, Calls};
use tracing::{warn};

use crate::bot_api::ReplyTarget;
use crate::db::HelperAccountDoc;
use crate::emoji::{self, tag};
use crate::format::{escape_html, friendly_error, html_mention};
use crate::handlers::owner;
use crate::markups::Btn;
use crate::session_migrate::{decode_legacy_session_string, migrate_pyrogram_sqlite_if_needed};
use crate::state::{
    AppState, HelperLoginStage, HelperRuntime, OwnerInputState, PendingHelperLogin, now_unix_f64,
};
use crate::telegram_helpers::{
    advance_or_finish_track, answer_callback, delete_chat_messages, ensure_helper_ready_with,
    inspect_channel_member, join_assistant_with, promote_helper_member, resolve_chat_peer_id,
    safe_edit_rich, safe_reply_rich, sync_installed_groups_helpers, unban_helper_if_banned,
};

pub static HELPER_PANEL_RE: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
    Regex::new(
        r"^(owner_helpers|helper_login_phone|helper_login_string|helper_login_cancel|helper_otp_(?:\d|del|submit|resend)|helper_view_-?\d+|helper_set_primary_-?\d+|helper_toggle_-?\d+|helper_check_-?\d+|helper_sync_one_-?\d+|helper_join_prompt_-?\d+|helper_delete_ask_-?\d+|helper_delete_confirm_-?\d+|helper_toggle_failover|helper_health_all|helper_sync_groups)$",
    )
    .expect("helper panel regex")
});

/// Attaches a `Calls` worker middleware + event listener to any connected helper `Client`.
pub fn spawn_helper_runtime_loops(
    state: Arc<AppState>,
    client: Client,
    calls: Arc<Calls>,
    helper_id: i64,
) {
    let rt_handle = tokio::runtime::Handle::current();
    let st_events = state.clone();
    calls.on_event(move |chat_id, event| {
        let st = st_events.clone();
        rt_handle.spawn(async move {
            match event {
                CallEvent::StreamEnded(_, _) => {
                    let run_id_opt = {
                        let map = st.current_playing.read().await;
                        let Some(d) = map.get(&chat_id) else {
                            return;
                        };
                        if d.helper_id != 0 && d.helper_id != helper_id {
                            return;
                        }
                        if now_unix_f64() < d.suppress_end_until {
                            return;
                        }
                        Some(d.run_id)
                    };
                    if let Some(run_id) = run_id_opt {
                        tracing::info!(
                            "tgcalls StreamEnded chat={chat_id} helper={helper_id} run_id={run_id}"
                        );
                        let _ = advance_or_finish_track(&st, chat_id, Some(run_id)).await;
                    }
                }
                CallEvent::Left | CallEvent::Ended => {
                    let event_name = match &event {
                        CallEvent::Left => "Left",
                        _ => "Ended",
                    };
                    tracing::info!(
                        "tgcalls CallEvent::{event_name} chat={chat_id} helper={helper_id}"
                    );
                    let removed = {
                        let lock = st.chat_lock(chat_id).await;
                        let _guard = lock.lock().await;
                        let belongs = {
                            let map = st.current_playing.read().await;
                            map.get(&chat_id)
                                .is_none_or(|d| d.helper_id == 0 || d.helper_id == helper_id)
                        };
                        if !belongs {
                            return;
                        }
                        st.call_tokens.write().await.remove(&chat_id);
                        let calls = if let Some(slot) = st.get_helper_runtime(helper_id).await {
                            slot.calls
                        } else {
                            st.calls.clone()
                        };
                        let _ = tokio::time::timeout(
                            Duration::from_secs(15),
                            calls.leave(chat_id),
                        )
                        .await;
                        let removed = { st.current_playing.write().await.remove(&chat_id) };
                        if removed.is_some() {
                            let _ = tokio::time::timeout(
                                Duration::from_secs(5),
                                st.db.clear_group_queue(chat_id),
                            )
                            .await;
                        }
                        removed
                    };
                    if let Some(d) = removed {
                        if let Some(mid) = d.panel_msg_id {
                            delete_chat_messages(&st.bot, chat_id, &[mid]).await;
                        }
                        if !d.path.is_empty() && Path::new(&d.path).exists() {
                            let _ = tokio::fs::remove_file(&d.path).await;
                        }
                    }
                }
                CallEvent::ParticipantUpdate { .. } => {}
            }
        });
    });

    let mut stream = client.stream_updates();
    let calls_dp = Calls::clone(&calls);
    let mut dp = Dispatcher::new();
    dp.middleware(calls_dp);
    tokio::spawn(async move {
        while let Some(upd) = stream.next().await {
            dp.dispatch(upd).await;
        }
    });
}

async fn fetch_password_token(cli: &Client) -> Result<PasswordToken> {
    let tl::enums::account::Password::Password(pw) =
        cli.invoke(&tl::functions::account::GetPassword {}).await?;
    Ok(PasswordToken { password: pw })
}

/// Attaches a connected helper client into `AppState` and records its DB profile.
#[allow(clippy::too_many_arguments)]
pub async fn attach_helper_client(
    state: &Arc<AppState>,
    client: Client,
    shutdown: Option<ShutdownToken>,
    calls: Arc<Calls>,
    session_file: String,
    phone_masked: Option<String>,
    added_by: i64,
    make_primary: bool,
) -> Result<HelperRuntime> {
    let me = client
        .get_me()
        .await
        .context("Failed to fetch helper user identity")?;
    let runtime = HelperRuntime {
        user_id: me.id,
        user: me.clone(),
        client: client.clone(),
        calls: calls.clone(),
        shutdown,
        session_file: session_file.clone(),
    };

    let exported = client.export_session_string().await.ok();
    let first_name = me.first_name.clone().unwrap_or_else(|| String::from("Helper"));
    let doc = HelperAccountDoc {
        user_id: me.id,
        first_name,
        username: me.username.clone().filter(|s| !s.is_empty()),
        phone_masked,
        session_file,
        session_string: exported,
        is_primary: make_primary,
        is_enabled: true,
        added_by,
        added_at: now_unix_f64() as i64,
        last_error: None,
    };

    let _ = state.db.upsert_helper(&doc).await;
    if make_primary {
        let _ = state.db.set_primary_helper(me.id).await;
    }
    state.register_helper(runtime.clone(), make_primary).await;
    spawn_helper_runtime_loops(state.clone(), client, calls, me.id);
    Ok(runtime)
}

/// Registers the primary startup assistant and connects any extra helpers saved in MongoDB.
pub async fn init_saved_helpers(state: &Arc<AppState>, startup_shutdown: Option<ShutdownToken>) {
    let base_helpers = state.db.list_helpers().await.unwrap_or_default();
    let has_other_primary = base_helpers.iter().any(|h| h.is_primary);

    if let Ok(me) = state.assistant.get_me().await {
        let make_primary = base_helpers
            .iter()
            .find(|h| h.user_id == me.id)
            .map(|h| h.is_primary)
            .unwrap_or(!has_other_primary);
        let session_file = String::from("HelperSession.ferogram.session");
        let existing_doc = state.db.get_helper(me.id).await.ok().flatten();
        let phone_masked = existing_doc.as_ref().and_then(|d| d.phone_masked.clone());
        let added_by = existing_doc.as_ref().map(|d| d.added_by).unwrap_or(state.config.sudo_id);

        if let Some(prev) = existing_doc {
            let mut updated = prev;
            updated.first_name = me.first_name.clone().unwrap_or_else(|| String::from("Helper"));
            updated.username = me.username.clone().filter(|s| !s.is_empty());
            updated.last_error = None;
            let _ = state.db.upsert_helper(&updated).await;
        } else {
            let exported = state.assistant.export_session_string().await.ok();
            let _ = state
                .db
                .upsert_helper(&HelperAccountDoc {
                    user_id: me.id,
                    first_name: me.first_name.clone().unwrap_or_else(|| String::from("Helper")),
                    username: me.username.clone().filter(|s| !s.is_empty()),
                    phone_masked,
                    session_file: session_file.clone(),
                    session_string: exported,
                    is_primary: make_primary,
                    is_enabled: true,
                    added_by,
                    added_at: now_unix_f64() as i64,
                    last_error: None,
                })
                .await;
        }

        let runtime = HelperRuntime {
            user_id: me.id,
            user: me.clone(),
            client: state.assistant.clone(),
            calls: state.calls.clone(),
            shutdown: startup_shutdown,
            session_file,
        };
        state.register_helper(runtime, make_primary).await;
        spawn_helper_runtime_loops(state.clone(), state.assistant.clone(), state.calls.clone(), me.id);
    }

    let startup_id = state.assistant.get_me().await.map(|u| u.id).unwrap_or(0);
    for h in base_helpers {
        if h.user_id == startup_id || !h.is_enabled {
            continue;
        }
        match connect_helper_from_doc(state, &h).await {
            Ok((cli, sd)) => {
                let calls = Arc::new(state.config.build_calls(cli.clone()));
                if let Err(e) = attach_helper_client(
                    state,
                    cli,
                    Some(sd),
                    calls,
                    h.session_file.clone(),
                    h.phone_masked.clone(),
                    h.added_by,
                    h.is_primary,
                )
                .await
                {
                    warn!(helper_id = h.user_id, error = %e, "Failed to attach saved helper");
                    let _ = state
                        .db
                        .set_helper_last_error(h.user_id, Some(&e.to_string()))
                        .await;
                }
            }
            Err(e) => {
                warn!(helper_id = h.user_id, error = %e, "Failed to reconnect saved helper");
                let _ = state
                    .db
                    .set_helper_last_error(h.user_id, Some(&e.to_string()))
                    .await;
            }
        }
    }
}

async fn connect_helper_from_doc(
    state: &AppState,
    doc: &HelperAccountDoc,
) -> Result<(Client, ShutdownToken)> {
    let sess_path = if !doc.session_file.is_empty() {
        Some(state.config.sessions_dir.join(&doc.session_file))
    } else {
        None
    };

    if let Some(ref p) = sess_path
        && p.exists()
    {
        let (cli, sd) = Client::builder()
            .api_id(state.config.api_id)
            .api_hash(state.config.api_hash.clone())
            .session(p)
            .connect()
            .await
            .with_context(|| format!("Connect helper session {}", p.display()))?;
        if cli.is_authorized().await? {
            return Ok((cli, sd));
        }
        sd.cancel();
    }

    if let Some(ref ss) = doc.session_string
        && !ss.trim().is_empty()
    {
        let (cli, sd) = connect_helper_by_session_string(
            state.config.api_id,
            &state.config.api_hash,
            ss,
            sess_path.as_deref(),
        )
        .await?;
        if cli.is_authorized().await? {
            return Ok((cli, sd));
        }
        sd.cancel();
    }

    Err(anyhow!("Saved helper session is missing or unauthorized"))
}

/// Connects using either a `ferogram` string session or a legacy Pyrogram/Telethon string session.
pub async fn connect_helper_by_session_string(
    api_id: i32,
    api_hash: &str,
    raw_session: &str,
    save_to_path: Option<&Path>,
) -> Result<(Client, ShutdownToken)> {
    let trimmed = raw_session.trim();
    if let Ok((cli, sd)) = Client::builder()
        .api_id(api_id)
        .api_hash(api_hash.to_string())
        .session_string(trimmed.to_string())
        .connect()
        .await
        && cli.is_authorized().await.unwrap_or(false)
    {
        if let Some(path) = save_to_path
            && let Ok(exported_native) = cli.export_native_session_string().await
            && let Ok(persisted) = ferogram_session::PersistedSession::from_string(&exported_native)
        {
            let _ = persisted.save_owner_only(path);
        }
        return Ok((cli, sd));
    }

    let persisted = decode_legacy_session_string(trimmed)?;
    let target_path = match save_to_path {
        Some(p) => p.to_path_buf(),
        None => std::env::temp_dir().join(format!("helper_import_{}.ferogram.session", uuid::Uuid::new_v4())),
    };
    persisted.save_owner_only(&target_path)?;
    let (cli, sd) = Client::builder()
        .api_id(api_id)
        .api_hash(api_hash.to_string())
        .session(&target_path)
        .connect()
        .await?;
    if !cli.is_authorized().await? {
        sd.cancel();
        return Err(anyhow!("Imported legacy session is unauthorized"));
    }
    Ok((cli, sd))
}

fn mask_phone(phone: &str) -> String {
    let chars: Vec<char> = phone.chars().collect();
    if chars.len() <= 5 {
        return String::from("****");
    }
    let head: String = chars.iter().take(4).collect();
    let tail: String = chars.iter().skip(chars.len() - 2).collect();
    format!("{head}****{tail}")
}

fn helper_display_label(doc: &HelperAccountDoc) -> String {
    match &doc.username {
        Some(u) if !u.is_empty() => format!("{} (@{u})", doc.first_name),
        _ => doc.first_name.clone(),
    }
}

pub async fn render_helpers_dashboard(
    state: &AppState,
    chat_id: i64,
    msg_id: i32,
) {
    let helpers = state.db.list_helpers().await.unwrap_or_default();
    let runtimes = state.helpers.read().await;
    let active_primary = *state.primary_helper_id.read().await;
    let failover_on = state.db.is_helper_failover_active().await.unwrap_or(true);
    let playing = state.current_playing.read().await;

    let bot_icon = tag(emoji::BOT);
    let check_ic = tag(emoji::CHECK);
    let close_ic = tag(emoji::CLOSE);

    let mut table_rows = String::new();
    let mut rows: Vec<Vec<Btn>> = Vec::new();

    if helpers.is_empty() {
        table_rows.push_str("<tr><td colspan=\"4\"><i>هیچ هلپری در دیتابیس ثبت نشده است.</i></td></tr>");
    } else {
        for h in &helpers {
            let online = runtimes.contains_key(&h.user_id);
            let is_primary = h.user_id == active_primary || h.is_primary;
            let active_streams = playing
                .values()
                .filter(|p| p.helper_id == h.user_id)
                .count();
            let status_txt = if !h.is_enabled {
                format!("غیرفعال {close_ic}")
            } else if online {
                format!("آنلاین {check_ic}")
            } else {
                format!("آفلاین {close_ic}")
            };
            let role_txt = if is_primary { "اصلی" } else { "رزرو" };
            let uname_txt = h
                .username
                .as_deref()
                .map(|u| format!("@{u}"))
                .unwrap_or_else(|| h.user_id.to_string());
            table_rows.push_str(&format!(
                "<tr><td>{}</td><td><code>{}</code></td><td>{status_txt}</td><td>{role_txt} ({active_streams})</td></tr>",
                escape_html(&h.first_name),
                escape_html(&uname_txt),
            ));
            let label = helper_display_label(h);
            rows.push(vec![Btn::cb_icon(
                if is_primary { emoji::STAR } else { emoji::BOT },
                label,
                format!("helper_view_{}", h.user_id),
            )]);
        }
    }

    let failover_txt = if failover_on {
        format!("فعال {check_ic}")
    } else {
        format!("غیرفعال {close_ic}")
    };

    let html = format!(
        r#"<h3>{bot_icon} مرکز مدیریت پیشرفته هلپرها</h3>
<table bordered striped compact>
<tr><th>نام</th><th>شناسه</th><th>وضعیت</th><th>نقش (پخش)</th></tr>
{table_rows}
</table>
<p><b>توزیع خودکار هنگام محدودیت:</b> {failover_txt}</p>
<footer>برای افزودن، تعویض هلپر اصلی یا ورود به اکانت جدید از دکمه های زیر استفاده کنید</footer>"#
    );

    rows.push(vec![
        Btn::cb_icon(emoji::CALL, "ورود با شماره", "helper_login_phone"),
        Btn::cb_icon(emoji::LINK, "ورود با سشن", "helper_login_string"),
    ]);
    rows.push(vec![
        Btn::cb_icon(emoji::REPLAY, "تست سلامت همه", "helper_health_all"),
        Btn::cb_icon(emoji::USERS, "همگام سازی گروه ها", "helper_sync_groups"),
    ]);
    rows.push(vec![Btn::cb_icon(
        if failover_on { emoji::CHECK } else { emoji::CLOSE },
        if failover_on {
            "توزیع خودکار: روشن"
        } else {
            "توزیع خودکار: خاموش"
        },
        "helper_toggle_failover",
    )]);
    rows.push(vec![Btn::cb_icon(
        emoji::BACK,
        "بازگشت به پنل مالک",
        "back_to_owner_panel",
    )]);

    safe_edit_rich(state, chat_id, msg_id, html, Some(&rows), true).await;
}

async fn render_helper_detail(state: &AppState, chat_id: i64, msg_id: i32, helper_id: i64) {
    let Ok(Some(doc)) = state.db.get_helper(helper_id).await else {
        render_helpers_dashboard(state, chat_id, msg_id).await;
        return;
    };
    let online = state.helpers.read().await.contains_key(&helper_id);
    let primary_id = *state.primary_helper_id.read().await;
    let is_primary = helper_id == primary_id || doc.is_primary;
    let streams = state
        .current_playing
        .read()
        .await
        .values()
        .filter(|p| p.helper_id == helper_id)
        .count();

    let bot_ic = tag(emoji::BOT);
    let check_ic = tag(emoji::CHECK);
    let close_ic = tag(emoji::CLOSE);

    let uname = doc
        .username
        .as_deref()
        .map(|u| format!("@{u}"))
        .unwrap_or_else(|| String::from("ندارد"));
    let phone = doc.phone_masked.as_deref().unwrap_or("ثبت نشده");
    let status_html = if !doc.is_enabled {
        format!("غیرفعال {close_ic}")
    } else if online {
        format!("متصل و آماده {check_ic}")
    } else {
        format!("قطع / نیازمند بررسی {close_ic}")
    };
    let err_row = if let Some(ref err) = doc.last_error {
        format!("<tr><td><b>آخرین خطا</b></td><td><code>{}</code></td></tr>", escape_html(err))
    } else {
        String::new()
    };

    let html = format!(
        r#"<h3>{bot_ic} مدیریت هلپر: {}</h3>
<table bordered striped compact>
<tr><th>مشخصه</th><th>مقدار</th></tr>
<tr><td><b>آیدی عددی</b></td><td><code>{}</code></td></tr>
<tr><td><b>یوزرنیم</b></td><td><code>{}</code></td></tr>
<tr><td><b>شماره</b></td><td><code>{}</code></td></tr>
<tr><td><b>وضعیت</b></td><td>{status_html}</td></tr>
<tr><td><b>نقش</b></td><td>{}</td></tr>
<tr><td><b>پخش های فعال</b></td><td><code>{streams}</code> گروه</td></tr>
{err_row}
</table>"#,
        escape_html(&doc.first_name),
        doc.user_id,
        escape_html(&uname),
        escape_html(phone),
        if is_primary { "هلپر اصلی (پیش فرض)" } else { "هلپر رزرو" },
    );

    let mut rows = vec![vec![Btn::copy_icon(
        emoji::CLIP,
        "کپی آیدی هلپر",
        doc.user_id.to_string(),
    )]];
    if !is_primary {
        rows.push(vec![Btn::cb_icon(
            emoji::STAR,
            "انتخاب به عنوان هلپر اصلی",
            format!("helper_set_primary_{helper_id}"),
        )]);
    }
    rows.push(vec![
        Btn::cb_icon(
            if doc.is_enabled { emoji::CLOSE } else { emoji::CHECK },
            if doc.is_enabled { "غیرفعال کردن" } else { "فعال و اتصال مجدد" },
            format!("helper_toggle_{helper_id}"),
        ),
        Btn::cb_icon(emoji::REPLAY, "بررسی اتصال", format!("helper_check_{helper_id}")),
    ]);
    rows.push(vec![
        Btn::cb_icon(
            emoji::USERS,
            "همگام سازی گروه ها",
            format!("helper_sync_one_{helper_id}"),
        ),
        Btn::cb_icon(
            emoji::ADD,
            "افزودن به گروه خاص",
            format!("helper_join_prompt_{helper_id}"),
        ),
    ]);
    rows.push(vec![Btn::cb_icon(
        emoji::TRASH,
        "حذف هلپر",
        format!("helper_delete_ask_{helper_id}"),
    )]);
    rows.push(vec![Btn::cb_icon(
        emoji::BACK,
        "بازگشت به لیست هلپرها",
        "owner_helpers",
    )]);

    safe_edit_rich(state, chat_id, msg_id, html, Some(&rows), true).await;
}

fn otp_keypad_rows(digits: &str) -> Vec<Vec<Btn>> {
    let display = if digits.is_empty() {
        String::from("منتظر وارد کردن ۵ رقم…")
    } else {
        digits.chars().map(|c| format!("{c} ")).collect::<String>().trim_end().to_string()
    };
    vec![
        vec![Btn::disabled_icon(emoji::LOCK, format!("کد: {display}"))],
        vec![
            Btn::cb("1", "helper_otp_1"),
            Btn::cb("2", "helper_otp_2"),
            Btn::cb("3", "helper_otp_3"),
        ],
        vec![
            Btn::cb("4", "helper_otp_4"),
            Btn::cb("5", "helper_otp_5"),
            Btn::cb("6", "helper_otp_6"),
        ],
        vec![
            Btn::cb("7", "helper_otp_7"),
            Btn::cb("8", "helper_otp_8"),
            Btn::cb("9", "helper_otp_9"),
        ],
        vec![
            Btn::cb_icon(emoji::LEFT, "پاک کردن", "helper_otp_del"),
            Btn::cb("0", "helper_otp_0"),
            Btn::cb_icon(emoji::CHECK, "تایید کد", "helper_otp_submit"),
        ],
        vec![
            Btn::cb_icon(emoji::REPLAY, "ارسال مجدد کد", "helper_otp_resend"),
            Btn::cb_icon(emoji::CLOSE, "انصراف", "helper_login_cancel"),
        ],
    ]
}

async fn render_otp_prompt(state: &AppState, chat_id: i64, msg_id: i32, phone: &str, digits: &str, note: Option<&str>) {
    let lock = tag(emoji::LOCK);
    let extra = note
        .map(|n| format!("<p><b>توجه:</b> {}</p>", escape_html(n)))
        .unwrap_or_default();
    let html = format!(
        r#"<h3>{lock} ورود کد تایید تلگرام</h3>
<p>کد تایید برای شماره <code>{}</code> ارسال شد.</p>
<p>برای جلوگیری از منقضی شدن کد در چت، ارقام کد را با کیبورد شیشه ای زیر وارد کرده و <b>تایید کد</b> را بزنید (یا به صورت فاصله دار مثل <code>1 2 3 4 5</code> بفرستید).</p>
{extra}"#,
        escape_html(&mask_phone(phone))
    );
    let rows = otp_keypad_rows(digits);
    safe_edit_rich(state, chat_id, msg_id, html, Some(&rows), true).await;
}

pub async fn cancel_pending_login(state: &AppState, user_id: i64) {
    let popped = state.helper_login_flows.lock().await.remove(&user_id);
    if let Some(flow) = popped {
        if let Some(sd) = flow.shutdown {
            sd.cancel();
        }
        if let Some(p) = flow.session_path
            && p.exists()
        {
            let _ = tokio::fs::remove_file(p).await;
        }
    }
}

pub async fn handle_callback(state: &Arc<AppState>, query: &CallbackQuery) -> bool {
    let Some(data) = query.data() else {
        return false;
    };
    if !HELPER_PANEL_RE.is_match(data) {
        return false;
    }
    let Some(chat_id) = query.chat_peer.as_ref().map(crate::format::peer_to_bot_id) else {
        return false;
    };
    let msg_id = query.message_id.unwrap_or(0);
    let user_id = query.user_id;

    // Strictly enforce Owner/God role on ALL helper management callbacks.
    if !owner::is_owner(state, user_id).await {
        answer_callback(
            state,
            query,
            Some("⛔️ مدیریت اکانت های هلپر فقط مخصوص مالک ربات است!"),
            true,
        )
        .await;
        return true;
    }

    match data {
        "owner_helpers" => {
            answer_callback(state, query, None, false).await;
            cancel_pending_login(state, user_id).await;
            state.owner_input_states.write().await.remove(&user_id);
            render_helpers_dashboard(state, chat_id, msg_id).await;
        }
        "helper_toggle_failover" => {
            answer_callback(state, query, None, false).await;
            let cur = state.db.is_helper_failover_active().await.unwrap_or(true);
            let _ = state.db.set_helper_failover_active(!cur).await;
            render_helpers_dashboard(state, chat_id, msg_id).await;
        }
        "helper_health_all" => {
            answer_callback(state, query, Some("در حال تست سلامت تمام هلپرها…"), false).await;
            let docs = state.db.list_helpers().await.unwrap_or_default();
            for h in docs {
                if let Some(slot) = state.get_helper_runtime(h.user_id).await {
                    match slot.client.get_me().await {
                        Ok(u) => {
                            let mut updated = h;
                            updated.first_name = u.first_name.unwrap_or_else(|| String::from("Helper"));
                            updated.username = u.username.filter(|s| !s.is_empty());
                            updated.last_error = None;
                            let _ = state.db.upsert_helper(&updated).await;
                        }
                        Err(e) => {
                            let _ = state.db.set_helper_last_error(h.user_id, Some(&e.to_string())).await;
                        }
                    }
                } else if h.is_enabled
                    && let Ok((cli, sd)) = connect_helper_from_doc(state, &h).await
                {
                    let calls = Arc::new(state.config.build_calls(cli.clone()));
                    let _ = attach_helper_client(
                        state,
                        cli,
                        Some(sd),
                        calls,
                        h.session_file.clone(),
                        h.phone_masked.clone(),
                        h.added_by,
                        h.is_primary,
                    )
                    .await;
                }
            }
            render_helpers_dashboard(state, chat_id, msg_id).await;
        }
        "helper_sync_groups" => {
            answer_callback(state, query, Some("در حال همگام سازی هلپر در گروه های نصب شده…"), false).await;
            let st = state.clone();
            tokio::spawn(async move {
                sync_installed_groups_helpers(st).await;
            });
            render_helpers_dashboard(state, chat_id, msg_id).await;
        }
        "helper_login_phone" => {
            if chat_id <= 0 {
                answer_callback(
                    state,
                    query,
                    Some("🔐 برای امنیت شماره و کد تایید، این بخش را فقط در پیوی ربات باز کنید."),
                    true,
                )
                .await;
                return true;
            }
            answer_callback(state, query, None, false).await;
            cancel_pending_login(state, user_id).await;
            state.helper_login_flows.lock().await.insert(
                user_id,
                PendingHelperLogin {
                    panel_chat_id: chat_id,
                    panel_msg_id: msg_id,
                    stage: HelperLoginStage::AwaitingPhone,
                    client: None,
                    shutdown: None,
                    session_path: None,
                },
            );
            let rows = vec![vec![Btn::cb_icon(emoji::CLOSE, "انصراف", "helper_login_cancel")]];
            let html = format!(
                r#"<h3>{} افزودن هلپر با شماره تلفن</h3>
<p>لطفا شماره اکانت هلپر را با کد کشور ارسال کنید (مثال: <code>+989123456789</code>):</p>
<footer>پیام شماره و رمز دو مرحله ای شما بلافاصله برای امنیت حذف می شود</footer>"#,
                tag(emoji::CALL)
            );
            safe_edit_rich(state, chat_id, msg_id, html, Some(&rows), true).await;
        }
        "helper_login_string" => {
            if chat_id <= 0 {
                answer_callback(
                    state,
                    query,
                    Some("🔐 برای امنیت نشست، سشن استرینگ را فقط در پیوی ربات ارسال کنید."),
                    true,
                )
                .await;
                return true;
            }
            answer_callback(state, query, None, false).await;
            cancel_pending_login(state, user_id).await;
            state.helper_login_flows.lock().await.insert(
                user_id,
                PendingHelperLogin {
                    panel_chat_id: chat_id,
                    panel_msg_id: msg_id,
                    stage: HelperLoginStage::AwaitingSessionString,
                    client: None,
                    shutdown: None,
                    session_path: None,
                },
            );
            let rows = vec![vec![Btn::cb_icon(emoji::CLOSE, "انصراف", "helper_login_cancel")]];
            let html = format!(
                r#"<h3>{} ورود هلپر با سشن استرینگ</h3>
<p>لطفا <code>SESSION_STRING</code> اکانت هلپر را ارسال کنید (پشتیبانی خودکار از نشست های Ferogram، Pyrogram و Telethon):</p>
<footer>پیام شما پس از دریافت بلافاصله حذف می شود</footer>"#,
                tag(emoji::LINK)
            );
            safe_edit_rich(state, chat_id, msg_id, html, Some(&rows), true).await;
        }
        "helper_login_cancel" => {
            answer_callback(state, query, Some("عملیات ورود لغو شد."), false).await;
            cancel_pending_login(state, user_id).await;
            state.owner_input_states.write().await.remove(&user_id);
            render_helpers_dashboard(state, chat_id, msg_id).await;
        }
        _ if data.starts_with("helper_otp_") => {
            let key = data.trim_start_matches("helper_otp_");
            handle_otp_button(state, query, chat_id, msg_id, user_id, key).await;
        }
        _ if data.starts_with("helper_view_") => {
            answer_callback(state, query, None, false).await;
            let hid: i64 = data.trim_start_matches("helper_view_").parse().unwrap_or(0);
            render_helper_detail(state, chat_id, msg_id, hid).await;
        }
        _ if data.starts_with("helper_set_primary_") => {
            let hid: i64 = data
                .trim_start_matches("helper_set_primary_")
                .parse()
                .unwrap_or(0);
            if !state.helpers.read().await.contains_key(&hid)
                && let Ok(Some(doc)) = state.db.get_helper(hid).await
                && let Ok((cli, sd)) = connect_helper_from_doc(state, &doc).await
            {
                let calls = Arc::new(state.config.build_calls(cli.clone()));
                let _ = attach_helper_client(
                    state,
                    cli,
                    Some(sd),
                    calls,
                    doc.session_file.clone(),
                    doc.phone_masked.clone(),
                    doc.added_by,
                    true,
                )
                .await;
            }
            if state.set_active_primary_helper(hid).await {
                let _ = state.db.set_primary_helper(hid).await;
                answer_callback(state, query, Some("✅ این اکانت به عنوان هلپر اصلی فعال شد."), true).await;
            } else {
                answer_callback(state, query, Some("❌ ابتدا وضعیت آنلاین بودن هلپر را بررسی کنید."), true).await;
            }
            render_helper_detail(state, chat_id, msg_id, hid).await;
        }
        _ if data.starts_with("helper_toggle_") => {
            let hid: i64 = data.trim_start_matches("helper_toggle_").parse().unwrap_or(0);
            let Ok(Some(doc)) = state.db.get_helper(hid).await else {
                answer_callback(state, query, Some("هلپر یافت نشد."), true).await;
                return true;
            };
            if doc.is_enabled {
                let _ = state.db.set_helper_enabled(hid, false).await;
                state.remove_helper_runtime(hid).await;
                answer_callback(state, query, Some("⏸ هلپر غیرفعال و از اتصال خارج شد."), true).await;
            } else {
                let _ = state.db.set_helper_enabled(hid, true).await;
                match connect_helper_from_doc(state, &doc).await {
                    Ok((cli, sd)) => {
                        let calls = Arc::new(state.config.build_calls(cli.clone()));
                        if let Err(e) = attach_helper_client(
                            state,
                            cli,
                            Some(sd),
                            calls,
                            doc.session_file.clone(),
                            doc.phone_masked.clone(),
                            doc.added_by,
                            doc.is_primary,
                        )
                        .await
                        {
                            answer_callback(state, query, Some(&format!("❌ خطا: {e}")), true).await;
                        } else {
                            answer_callback(state, query, Some("✅ هلپر دوباره متصل و فعال شد."), true).await;
                        }
                    }
                    Err(e) => {
                        let _ = state.db.set_helper_last_error(hid, Some(&e.to_string())).await;
                        answer_callback(state, query, Some(&format!("❌ خطای اتصال: {e}")), true).await;
                    }
                }
            }
            render_helper_detail(state, chat_id, msg_id, hid).await;
        }
        _ if data.starts_with("helper_check_") => {
            let hid: i64 = data.trim_start_matches("helper_check_").parse().unwrap_or(0);
            if let Some(slot) = state.get_helper_runtime(hid).await {
                match slot.client.get_me().await {
                    Ok(u) => {
                        if let Ok(Some(mut doc)) = state.db.get_helper(hid).await {
                            doc.first_name = u.first_name.unwrap_or_else(|| String::from("Helper"));
                            doc.username = u.username.filter(|s| !s.is_empty());
                            doc.last_error = None;
                            let _ = state.db.upsert_helper(&doc).await;
                        }
                        answer_callback(state, query, Some("✅ اتصال هلپر سالم و آنلاین است."), true).await;
                    }
                    Err(e) => {
                        let _ = state.db.set_helper_last_error(hid, Some(&e.to_string())).await;
                        answer_callback(state, query, Some(&format!("⚠️ خطا: {e}")), true).await;
                    }
                }
            } else {
                answer_callback(state, query, Some("ℹ️ هلپر در حال حاضر خاموش یا آفلاین است."), true).await;
            }
            render_helper_detail(state, chat_id, msg_id, hid).await;
        }
        _ if data.starts_with("helper_sync_one_") => {
            let hid: i64 = data.trim_start_matches("helper_sync_one_").parse().unwrap_or(0);
            let Some(slot) = state.get_helper_runtime(hid).await else {
                answer_callback(state, query, Some("❌ این هلپر آنلاین نیست."), true).await;
                return true;
            };
            answer_callback(state, query, Some("⏳ در حال همگام سازی با گروه های نصب شده…"), false).await;
            let ids = state.db.list_group_ids().await.unwrap_or_default();
            let mut ok_count = 0usize;
            for gid in &ids {
                let (ok, _, _) = ensure_helper_ready_with(state, &slot, *gid, false).await;
                if ok {
                    ok_count += 1;
                }
            }
            let warn_txt = format!("همگام سازی پایان یافت: {ok_count} از {} گروه", ids.len());
            let _ = state.db.set_helper_last_error(hid, None).await;
            render_helper_detail(state, chat_id, msg_id, hid).await;
            let _ = safe_reply_rich(
                state,
                chat_id,
                ReplyTarget::on(msg_id),
                format!("<h4>{} گزارش همگام سازی</h4><p>{warn_txt}</p>", tag(emoji::CHECK)),
                None,
            )
            .await;
        }
        _ if data.starts_with("helper_join_prompt_") => {
            let hid: i64 = data
                .trim_start_matches("helper_join_prompt_")
                .parse()
                .unwrap_or(0);
            answer_callback(state, query, None, false).await;
            state.owner_input_states.write().await.insert(
                user_id,
                OwnerInputState::HelperJoinGroup {
                    helper_id: hid,
                    panel_msg_id: msg_id,
                },
            );
            let rows = vec![vec![Btn::cb_icon(emoji::CLOSE, "انصراف", format!("helper_view_{hid}"))]];
            let html = format!(
                r#"<h4>{} افزودن هلپر به گروه</h4>
<p>آیدی عددی گروه (مثال: <code>-100123456789</code>) یا یوزرنیم / لینک دعوت گروه را ارسال کنید:</p>"#,
                tag(emoji::ADD)
            );
            safe_edit_rich(state, chat_id, msg_id, html, Some(&rows), true).await;
        }
        _ if data.starts_with("helper_delete_ask_") => {
            let hid: i64 = data
                .trim_start_matches("helper_delete_ask_")
                .parse()
                .unwrap_or(0);
            answer_callback(state, query, None, false).await;
            let rows = vec![
                vec![
                    Btn::cb_icon(emoji::CHECK, "بله، حذف شود", format!("helper_delete_confirm_{hid}")),
                    Btn::cb_icon(emoji::CLOSE, "خیر، بازگشت", format!("helper_view_{hid}")),
                ],
            ];
            let html = format!(
                "<h4>{} تایید حذف هلپر</h4><p>آیا از حذف هلپر <code>{hid}</code> مطمئن هستید؟</p>",
                tag(emoji::WARN)
            );
            safe_edit_rich(state, chat_id, msg_id, html, Some(&rows), true).await;
        }
        _ if data.starts_with("helper_delete_confirm_") => {
            let hid: i64 = data
                .trim_start_matches("helper_delete_confirm_")
                .parse()
                .unwrap_or(0);
            let all = state.db.list_helpers().await.unwrap_or_default();
            if all.len() <= 1 {
                answer_callback(
                    state,
                    query,
                    Some("⚠️ حداقل یک هلپر باید در سیستم باقی بماند؛ ابتدا هلپر جایگزین اضافه کنید."),
                    true,
                )
                .await;
                render_helper_detail(state, chat_id, msg_id, hid).await;
                return true;
            }
            if let Some(doc) = all.iter().find(|h| h.user_id == hid)
                && !doc.session_file.is_empty()
                && doc.session_file != "HelperSession.ferogram.session"
            {
                let p = state.config.sessions_dir.join(&doc.session_file);
                if p.exists() {
                    let _ = tokio::fs::remove_file(p).await;
                }
            }
            state.remove_helper_runtime(hid).await;
            let _ = state.db.delete_helper(hid).await;
            if let Some(next_id) = state.helpers.read().await.keys().next().copied() {
                let _ = state.db.set_primary_helper(next_id).await;
                state.set_active_primary_helper(next_id).await;
            }
            answer_callback(state, query, Some("🗑 هلپر با موفقیت حذف شد."), true).await;
            render_helpers_dashboard(state, chat_id, msg_id).await;
        }
        _ => return false,
    }

    true
}

async fn handle_otp_button(
    state: &Arc<AppState>,
    query: &CallbackQuery,
    chat_id: i64,
    msg_id: i32,
    user_id: i64,
    key: &str,
) {
    let mut flow_opt = state.helper_login_flows.lock().await.remove(&user_id);
    let Some(mut flow) = flow_opt.take() else {
        answer_callback(state, query, Some("❌ نشست ورود منقضی شده است."), true).await;
        render_helpers_dashboard(state, chat_id, msg_id).await;
        return;
    };

    let (phone, token, mut entered_digits) = match flow.stage {
        HelperLoginStage::AwaitingCode {
            phone,
            token,
            entered_digits,
        } => (phone, token, entered_digits),
        other => {
            flow.stage = other;
            state.helper_login_flows.lock().await.insert(user_id, flow);
            answer_callback(state, query, Some("این مرحله فعال نیست."), false).await;
            return;
        }
    };

    match key {
        "del" => {
            entered_digits.pop();
            answer_callback(state, query, None, false).await;
            flow.stage = HelperLoginStage::AwaitingCode {
                phone: phone.clone(),
                token,
                entered_digits: entered_digits.clone(),
            };
            let p_chat = flow.panel_chat_id;
            let p_msg = flow.panel_msg_id;
            state.helper_login_flows.lock().await.insert(user_id, flow);
            render_otp_prompt(state, p_chat, p_msg, &phone, &entered_digits, None).await;
        }
        "resend" => {
            let Some(cli) = flow.client.clone() else {
                answer_callback(state, query, Some("اتصال برقرار نیست."), true).await;
                return;
            };
            answer_callback(state, query, Some("در حال ارسال مجدد کد…"), false).await;
            match cli.request_login_code(&phone).await {
                Ok(SendCodeOutcome::CodeRequired(new_token)) => {
                    flow.stage = HelperLoginStage::AwaitingCode {
                        phone: phone.clone(),
                        token: new_token,
                        entered_digits: String::new(),
                    };
                    let p_chat = flow.panel_chat_id;
                    let p_msg = flow.panel_msg_id;
                    state.helper_login_flows.lock().await.insert(user_id, flow);
                    render_otp_prompt(state, p_chat, p_msg, &phone, "", Some("کد جدید ارسال شد.")).await;
                }
                Ok(SendCodeOutcome::AlreadyAuthorized(_)) => {
                    flow.stage = HelperLoginStage::AwaitingPhone;
                    finish_login_client(state, flow, Some(phone), user_id).await;
                }
                Err(e) => {
                    flow.stage = HelperLoginStage::AwaitingCode {
                        phone: phone.clone(),
                        token,
                        entered_digits: entered_digits.clone(),
                    };
                    let p_chat = flow.panel_chat_id;
                    let p_msg = flow.panel_msg_id;
                    state.helper_login_flows.lock().await.insert(user_id, flow);
                    render_otp_prompt(state, p_chat, p_msg, &phone, &entered_digits, Some(&e.to_string())).await;
                }
            }
        }
        "submit" => {
            if entered_digits.len() < 4 {
                answer_callback(state, query, Some("لطفا ارقام کد را کامل وارد کنید."), true).await;
                flow.stage = HelperLoginStage::AwaitingCode {
                    phone,
                    token,
                    entered_digits,
                };
                state.helper_login_flows.lock().await.insert(user_id, flow);
                return;
            }
            answer_callback(state, query, Some("در حال بررسی کد تایید…"), false).await;
            flow.stage = HelperLoginStage::AwaitingPhone;
            submit_otp_code(state, flow, phone, token, &entered_digits, user_id).await;
        }
        d if d.len() == 1 && d.chars().all(|c| c.is_ascii_digit()) => {
            if entered_digits.len() < 8 {
                entered_digits.push_str(d);
            }
            answer_callback(state, query, None, false).await;
            flow.stage = HelperLoginStage::AwaitingCode {
                phone: phone.clone(),
                token,
                entered_digits: entered_digits.clone(),
            };
            let p_chat = flow.panel_chat_id;
            let p_msg = flow.panel_msg_id;
            state.helper_login_flows.lock().await.insert(user_id, flow);
            render_otp_prompt(state, p_chat, p_msg, &phone, &entered_digits, None).await;
        }
        _ => {
            flow.stage = HelperLoginStage::AwaitingCode {
                phone,
                token,
                entered_digits,
            };
            state.helper_login_flows.lock().await.insert(user_id, flow);
        }
    }
}

async fn submit_otp_code(
    state: &Arc<AppState>,
    mut flow: PendingHelperLogin,
    phone: String,
    token: ferogram::LoginToken,
    code: &str,
    user_id: i64,
) {
    let Some(cli) = flow.client.clone() else {
        if let Some(sd) = flow.shutdown {
            sd.cancel();
        }
        return;
    };
    let p_chat = flow.panel_chat_id;
    let p_msg = flow.panel_msg_id;
    match cli.sign_in(&token, code).await {
        Ok(_) => {
            finish_login_client(state, flow, Some(phone), user_id).await;
        }
        Err(SignInError::PasswordRequired(pw_token)) => {
            let hint_line = pw_token
                .hint()
                .filter(|s| !s.is_empty())
                .map(|h| format!("<p>راهنمای رمز: <code>{}</code></p>", escape_html(h)))
                .unwrap_or_default();
            flow.stage = HelperLoginStage::AwaitingPassword {
                phone_masked: Some(mask_phone(&phone)),
                pw_token,
            };
            state.helper_login_flows.lock().await.insert(user_id, flow);
            let rows = vec![vec![Btn::cb_icon(emoji::CLOSE, "انصراف", "helper_login_cancel")]];
            let html = format!(
                r#"<h3>{} تایید رمز دو مرحله ای (2FA)</h3>
<p>این اکانت دارای تایید دو مرحله ای است؛ لطفا <b>رمز عبور تلگرام</b> را ارسال کنید:</p>
{hint_line}
<footer>پیام رمز بلافاصله برای امنیت حذف خواهد شد</footer>"#,
                tag(emoji::LOCK)
            );
            safe_edit_rich(state, p_chat, p_msg, html, Some(&rows), true).await;
        }
        Err(SignInError::InvalidCode) => {
            flow.stage = HelperLoginStage::AwaitingCode {
                phone: phone.clone(),
                token,
                entered_digits: String::new(),
            };
            state.helper_login_flows.lock().await.insert(user_id, flow);
            render_otp_prompt(state, p_chat, p_msg, &phone, "", Some("کد وارد شده اشتباه یا منقضی است؛ دوباره تلاش کنید.")).await;
        }
        Err(SignInError::SignUpRequired) => {
            if let Some(sd) = flow.shutdown {
                sd.cancel();
            }
            let rows = vec![vec![Btn::cb_icon(emoji::BACK, "بازگشت", "owner_helpers")]];
            safe_edit_rich(
                state,
                p_chat,
                p_msg,
                format!("<h4>{} حساب ثبت نشده</h4><p>این شماره هنوز حساب تلگرام ندارد.</p>", tag(emoji::WARN)),
                Some(&rows),
                true,
            )
            .await;
        }
        Err(SignInError::Other(e)) => {
            flow.stage = HelperLoginStage::AwaitingCode {
                phone: phone.clone(),
                token,
                entered_digits: String::new(),
            };
            state.helper_login_flows.lock().await.insert(user_id, flow);
            render_otp_prompt(state, p_chat, p_msg, &phone, "", Some(&e.to_string())).await;
        }
    }
}

async fn finish_login_client(
    state: &Arc<AppState>,
    flow: PendingHelperLogin,
    raw_phone: Option<String>,
    user_id: i64,
) {
    let p_chat = flow.panel_chat_id;
    let p_msg = flow.panel_msg_id;
    let Some(cli) = flow.client else {
        return;
    };
    let _ = cli.save_session().await;
    let me = match cli.get_me().await {
        Ok(u) => u,
        Err(e) => {
            if let Some(sd) = flow.shutdown {
                sd.cancel();
            }
            let rows = vec![vec![Btn::cb_icon(emoji::BACK, "بازگشت", "owner_helpers")]];
            safe_edit_rich(state, p_chat, p_msg, friendly_error(&e.to_string(), "ورود هلپر"), Some(&rows), true).await;
            return;
        }
    };

    let final_filename = format!("helper_{}.ferogram.session", me.id);
    let final_path = state.config.sessions_dir.join(&final_filename);
    if let Some(src_path) = flow.session_path
        && src_path != final_path
        && src_path.exists()
    {
        let _ = tokio::fs::copy(&src_path, &final_path).await;
        let _ = tokio::fs::remove_file(&src_path).await;
    }

    let make_primary = state.helpers.read().await.is_empty();
    let calls = Arc::new(state.config.build_calls(cli.clone()));
    let phone_masked = raw_phone.as_deref().map(mask_phone);
    match attach_helper_client(
        state,
        cli,
        flow.shutdown,
        calls,
        final_filename,
        phone_masked,
        user_id,
        make_primary,
    )
    .await
    {
        Ok(rt) => {
            let mention = html_mention(rt.user_id, &me.first_name.unwrap_or_else(|| String::from("Helper")));
            let uname = rt
                .user
                .username
                .as_deref()
                .map(|u| format!("@{u}"))
                .unwrap_or_else(|| String::from("ندارد"));
            let html = format!(
                r#"<h3>{} اکانت هلپر با موفقیت متصل شد</h3>
<table bordered compact>
<tr><th>نام</th><td>{mention}</td></tr>
<tr><th>یوزرنیم</th><td><code>{}</code></td></tr>
<tr><th>آیدی عددی</th><td><code>{}</code></td></tr>
</table>"#,
                tag(emoji::CHECK),
                escape_html(&uname),
                rt.user_id
            );
            let rows = vec![
                vec![Btn::cb_icon(emoji::STAR, "انتخاب به عنوان هلپر اصلی", format!("helper_set_primary_{}", rt.user_id))],
                vec![Btn::cb_icon(emoji::BACK, "مدیریت هلپرها", "owner_helpers")],
            ];
            safe_edit_rich(state, p_chat, p_msg, html, Some(&rows), true).await;
        }
        Err(e) => {
            let rows = vec![vec![Btn::cb_icon(emoji::BACK, "بازگشت", "owner_helpers")]];
            safe_edit_rich(state, p_chat, p_msg, friendly_error(&e.to_string(), "ثبت هلپر"), Some(&rows), true).await;
        }
    }
}

pub async fn handle_input_message(state: &Arc<AppState>, msg: &IncomingMessage) -> bool {
    let Some(user_id) = msg.sender_user_id() else {
        return false;
    };
    let Some(chat_id) = msg.peer_id().map(crate::format::peer_to_bot_id) else {
        return false;
    };

    // Handle active OwnerInputState::HelperJoinGroup
    let is_join_input = {
        let map = state.owner_input_states.read().await;
        matches!(map.get(&user_id), Some(OwnerInputState::HelperJoinGroup { .. }))
    };
    if is_join_input && owner::is_owner(state, user_id).await {
        let Some(text) = msg.text().map(str::trim) else {
            return false;
        };
        let state_entry = state.owner_input_states.write().await.remove(&user_id);
        if let Some(OwnerInputState::HelperJoinGroup {
            helper_id,
            panel_msg_id,
        }) = state_entry
        {
            let Some(slot) = state.get_helper_runtime(helper_id).await else {
                safe_reply_rich(
                    state,
                    chat_id,
                    ReplyTarget::from_msg(msg),
                    format!("<h4>{} هلپر آنلاین نیست</h4>", tag(emoji::CLOSE)),
                    None,
                )
                .await;
                return true;
            };
            let result_html = join_helper_target_chat(state, &slot, text).await;
            safe_reply_rich(state, chat_id, ReplyTarget::from_msg(msg), result_html, None).await;
            render_helper_detail(state, chat_id, panel_msg_id, helper_id).await;
            return true;
        }
    }

    let flow_opt = state.helper_login_flows.lock().await.remove(&user_id);
    let Some(mut flow) = flow_opt else {
        return false;
    };

    if !msg.is_private() || !owner::is_owner(state, user_id).await {
        state.helper_login_flows.lock().await.insert(user_id, flow);
        return false;
    }

    let Some(raw_text) = msg.text().map(str::trim) else {
        state.helper_login_flows.lock().await.insert(user_id, flow);
        return false;
    };
    let p_chat = flow.panel_chat_id;
    let p_msg = flow.panel_msg_id;
    let msg_id = msg.id();

    match flow.stage {
        HelperLoginStage::AwaitingPhone => {
            delete_chat_messages(&state.bot, chat_id, &[msg_id]).await;
            let phone: String = raw_text
                .chars()
                .filter(|c| c.is_ascii_digit() || *c == '+')
                .collect();
            if phone.len() < 7 {
                state.helper_login_flows.lock().await.insert(user_id, flow);
                let rows = vec![vec![Btn::cb_icon(emoji::CLOSE, "انصراف", "helper_login_cancel")]];
                safe_edit_rich(
                    state,
                    p_chat,
                    p_msg,
                    format!("<h4>{} شماره نامعتبر</h4><p>شماره را همراه کد کشور بفرستید (مثال: <code>+989123456789</code>):</p>", tag(emoji::WARN)),
                    Some(&rows),
                    true,
                )
                .await;
                return true;
            }
            let tmp_path = state
                .config
                .sessions_dir
                .join(format!("pending_helper_{}.ferogram.session", uuid::Uuid::new_v4()));
            match Client::builder()
                .api_id(state.config.api_id)
                .api_hash(state.config.api_hash.clone())
                .session(&tmp_path)
                .connect()
                .await
            {
                Ok((cli, sd)) => match cli.request_login_code(&phone).await {
                    Ok(SendCodeOutcome::CodeRequired(token)) => {
                        flow.client = Some(cli);
                        flow.shutdown = Some(sd);
                        flow.session_path = Some(tmp_path);
                        flow.stage = HelperLoginStage::AwaitingCode {
                            phone: phone.clone(),
                            token,
                            entered_digits: String::new(),
                        };
                        state.helper_login_flows.lock().await.insert(user_id, flow);
                        render_otp_prompt(state, p_chat, p_msg, &phone, "", None).await;
                    }
                    Ok(SendCodeOutcome::AlreadyAuthorized(_)) => {
                        flow.client = Some(cli);
                        flow.shutdown = Some(sd);
                        flow.session_path = Some(tmp_path);
                        finish_login_client(state, flow, Some(phone), user_id).await;
                    }
                    Err(e) => {
                        sd.cancel();
                        let _ = tokio::fs::remove_file(&tmp_path).await;
                        state.helper_login_flows.lock().await.insert(user_id, flow);
                        let rows = vec![vec![Btn::cb_icon(emoji::CLOSE, "انصراف", "helper_login_cancel")]];
                        safe_edit_rich(
                            state,
                            p_chat,
                            p_msg,
                            format!(
                                "<h4>{} خطا در ارسال کد</h4><p>{}</p><p>شماره دیگری بفرستید یا انصراف بزنید:</p>",
                                tag(emoji::CLOSE),
                                escape_html(&e.to_string())
                            ),
                            Some(&rows),
                            true,
                        )
                        .await;
                    }
                },
                Err(e) => {
                    let _ = tokio::fs::remove_file(&tmp_path).await;
                    state.helper_login_flows.lock().await.insert(user_id, flow);
                    let rows = vec![vec![Btn::cb_icon(emoji::CLOSE, "انصراف", "helper_login_cancel")]];
                    safe_edit_rich(
                        state,
                        p_chat,
                        p_msg,
                        friendly_error(&e.to_string(), "اتصال به تلگرام"),
                        Some(&rows),
                        true,
                    )
                    .await;
                }
            }
            true
        }
        HelperLoginStage::AwaitingCode {
            phone,
            token,
            entered_digits,
        } => {
            delete_chat_messages(&state.bot, chat_id, &[msg_id]).await;
            let code: String = raw_text.chars().filter(|c| c.is_ascii_digit()).collect();
            if code.len() < 4 {
                flow.stage = HelperLoginStage::AwaitingCode {
                    phone: phone.clone(),
                    token,
                    entered_digits: entered_digits.clone(),
                };
                state.helper_login_flows.lock().await.insert(user_id, flow);
                render_otp_prompt(
                    state,
                    p_chat,
                    p_msg,
                    &phone,
                    &entered_digits,
                    Some("کد باید شامل حداقل ۴ رقم باشد؛ از دکمه های زیر استفاده کنید."),
                )
                .await;
                return true;
            }
            flow.stage = HelperLoginStage::AwaitingPhone;
            submit_otp_code(state, flow, phone, token, &code, user_id).await;
            true
        }
        HelperLoginStage::AwaitingPassword {
            phone_masked,
            pw_token,
        } => {
            delete_chat_messages(&state.bot, chat_id, &[msg_id]).await;
            let Some(cli) = flow.client.clone() else {
                if let Some(sd) = flow.shutdown {
                    sd.cancel();
                }
                return true;
            };
            match cli.check_password(*pw_token, raw_text.as_bytes()).await {
                Ok(_) => {
                    flow.stage = HelperLoginStage::AwaitingPhone;
                    finish_login_client(state, flow, phone_masked, user_id).await;
                }
                Err(_) => {
                    match fetch_password_token(&cli).await {
                        Ok(next_pw) => {
                            flow.stage = HelperLoginStage::AwaitingPassword {
                                phone_masked,
                                pw_token: Box::new(next_pw),
                            };
                            state.helper_login_flows.lock().await.insert(user_id, flow);
                            let rows = vec![vec![Btn::cb_icon(emoji::CLOSE, "انصراف", "helper_login_cancel")]];
                            safe_edit_rich(
                                state,
                                p_chat,
                                p_msg,
                                format!("<h4>{} رمز نادرست</h4><p>رمز عبور دو مرحله ای اشتباه بود؛ دوباره ارسال کنید:</p>", tag(emoji::WARN)),
                                Some(&rows),
                                true,
                            )
                            .await;
                        }
                        Err(e) => {
                            if let Some(sd) = flow.shutdown {
                                sd.cancel();
                            }
                            let rows = vec![vec![Btn::cb_icon(emoji::BACK, "بازگشت", "owner_helpers")]];
                            safe_edit_rich(state, p_chat, p_msg, friendly_error(&e.to_string(), "بررسی رمز"), Some(&rows), true).await;
                        }
                    }
                }
            }
            true
        }
        HelperLoginStage::AwaitingSessionString => {
            delete_chat_messages(&state.bot, chat_id, &[msg_id]).await;
            let tmp_path = state
                .config
                .sessions_dir
                .join(format!("pending_ss_{}.ferogram.session", uuid::Uuid::new_v4()));
            match connect_helper_by_session_string(
                state.config.api_id,
                &state.config.api_hash,
                raw_text,
                Some(&tmp_path),
            )
            .await
            {
                Ok((cli, sd)) => {
                    flow.client = Some(cli);
                    flow.shutdown = Some(sd);
                    flow.session_path = Some(tmp_path);
                    finish_login_client(state, flow, None, user_id).await;
                }
                Err(e) => {
                    let _ = tokio::fs::remove_file(&tmp_path).await;
                    state.helper_login_flows.lock().await.insert(user_id, flow);
                    let rows = vec![vec![Btn::cb_icon(emoji::CLOSE, "انصراف", "helper_login_cancel")]];
                    safe_edit_rich(
                        state,
                        p_chat,
                        p_msg,
                        format!(
                            "<h4>{} سشن نامعتبر</h4><p>{}</p><p>یک سشن معتبر بفرستید یا انصراف بزنید:</p>",
                            tag(emoji::CLOSE),
                            escape_html(&e.to_string())
                        ),
                        Some(&rows),
                        true,
                    )
                    .await;
                }
            }
            true
        }
    }
}

async fn join_helper_target_chat(
    state: &AppState,
    slot: &HelperRuntime,
    target_input: &str,
) -> String {
    let trimmed = target_input.trim();
    if trimmed.contains("t.me/+") || trimmed.contains("joinchat/") {
        return match slot.client.join_link(trimmed).await {
            Ok(_) => format!(
                "<h4>{} عضویت انجام شد</h4><p>هلپر با موفقیت وارد لینک دعوت شد.</p>",
                tag(emoji::CHECK)
            ),
            Err(e) => friendly_error(&e.to_string(), "ورود با لینک دعوت"),
        };
    }

    if let Some(chat_id) = resolve_chat_peer_id(&state.bot, trimmed).await {
        let (ok, err) = join_assistant_with(state, slot, chat_id).await;
        if ok {
            let _ = promote_helper_member(&state.bot, chat_id, slot.user_id, false).await;
            let _ = unban_helper_if_banned(&state.bot, chat_id, slot.user_id).await;
            return format!(
                "<h4>{} هلپر اضافه شد</h4><p>هلپر <code>{}</code> با موفقیت در گروه <code>{chat_id}</code> عضو شد.</p>",
                tag(emoji::CHECK),
                slot.user_id
            );
        }
        if let Some(msg) = err {
            return msg;
        }
    }

    let normalized = trimmed
        .trim_start_matches("https://t.me/")
        .trim_start_matches("http://t.me/")
        .trim_start_matches("t.me/")
        .trim_start_matches('@');
    if !normalized.is_empty() && slot.client.join_chat(normalized).await.is_ok() {
        return format!(
            "<h4>{} عضویت انجام شد</h4><p>هلپر در چت <code>@{}</code> عضو شد.</p>",
            tag(emoji::CHECK),
            escape_html(normalized)
        );
    }

    if let Ok(chat_id) = trimmed.parse::<i64>()
        && let Ok(mem) = inspect_channel_member(&state.bot, chat_id, slot.user_id).await
        && mem.in_chat
    {
        return format!(
            "<h4>{} هلپر از قبل عضو است</h4><p>اکانت دستیار در این گروه حضور دارد.</p>",
            tag(emoji::INFO)
        );
    }

    format!(
        "<h4>{} گروه یافت نشد</h4><p>گروه یا لینک دعوت معتبر نبود؛ مطمئن شوید ربات در گروه عضو و ادمین است.</p>",
        tag(emoji::CLOSE)
    )
}

/// Interactive terminal login wizard invoked via `music-player-bot --login-helper`.
pub async fn cli_interactive_helper_login(cfg: &crate::config::Config) -> Result<()> {
    use std::io::{self, Write};
    let stdin = io::stdin();
    let mut stdout = io::stdout();

    println!("SpectorDev Rust Helper Login Wizard");
    let _ = stdout.flush();

    let sess_path = cfg.helper_ferogram_session_path();
    let (cli, sd) = Client::builder()
        .api_id(cfg.api_id)
        .api_hash(cfg.api_hash.clone())
        .session(&sess_path)
        .connect()
        .await
        .context("Failed to connect to Telegram MTProto")?;

    let already = cli.is_authorized().await.unwrap_or(false);
    if !already {
        print!("Helper Phone Number (e.g. +989123456789): ");
        stdout.flush()?;
        let mut phone = String::new();
        stdin.read_line(&mut phone)?;
        let phone = phone.trim().to_string();
        match cli.request_login_code(&phone).await? {
            SendCodeOutcome::AlreadyAuthorized(_) => {}
            SendCodeOutcome::CodeRequired(mut token) => loop {
                print!("Enter Telegram OTP code (or 'r' to resend): ");
                stdout.flush()?;
                let mut code = String::new();
                stdin.read_line(&mut code)?;
                let code_clean: String = code.trim().chars().filter(|c| !c.is_whitespace() && *c != '-').collect();
                if code_clean.eq_ignore_ascii_case("r") {
                    if let SendCodeOutcome::CodeRequired(nt) = cli.request_login_code(&phone).await? {
                        token = nt;
                        println!("Code resent.");
                    }
                    continue;
                }
                match cli.sign_in(&token, &code_clean).await {
                    Ok(_) => break,
                    Err(SignInError::PasswordRequired(pw_box)) => {
                        let mut pw_token = *pw_box;
                        loop {
                            print!("Enter 2FA Cloud Password (or 'q' to cancel): ");
                            stdout.flush()?;
                            let mut pwd = String::new();
                            stdin.read_line(&mut pwd)?;
                            let pwd = pwd.trim_end_matches(&['\r', '\n'][..]);
                            if pwd == "q" {
                                sd.cancel();
                                return Err(anyhow!("Cancelled 2FA verification"));
                            }
                            match cli.check_password(pw_token, pwd.as_bytes()).await {
                                Ok(_) => break,
                                Err(e) => {
                                    eprintln!("2FA failed: {e}");
                                    pw_token = fetch_password_token(&cli).await?;
                                }
                            }
                        }
                        break;
                    }
                    Err(SignInError::InvalidCode) => {
                        eprintln!("Invalid or expired code; please try again.");
                    }
                    Err(e) => {
                        sd.cancel();
                        return Err(anyhow!("Sign-in failed: {e}"));
                    }
                }
            },
        }
    }

    cli.save_session().await?;
    let me = cli.get_me().await?;
    let exported = cli.export_session_string().await.unwrap_or_default();
    let uname = me
        .username
        .as_deref()
        .map(|u| format!("@{u}"))
        .unwrap_or_default();
    let fname = me.first_name.as_deref().unwrap_or("Helper");
    println!("HELPER_LOGIN_OK user_id={} username={} name={}", me.id, uname, fname);
    println!("HELPER_SESSION_STRING={}", exported);
    sd.cancel();
    Ok(())
}

/// Verifies saved helper session / string session non-interactively via `--verify-helper`.
pub async fn cli_verify_helper(cfg: &crate::config::Config) -> Result<()> {
    let _ = migrate_pyrogram_sqlite_if_needed(
        &cfg.helper_sqlite_session_path(),
        &cfg.helper_ferogram_session_path(),
    );

    let (cli, sd) = if !cfg.session_string.is_empty() {
        connect_helper_by_session_string(
            cfg.api_id,
            &cfg.api_hash,
            &cfg.session_string,
            Some(&cfg.helper_ferogram_session_path()),
        )
        .await?
    } else {
        let path = cfg.helper_ferogram_session_path();
        if !path.exists() {
            return Err(anyhow!("Missing helper session at {}", path.display()));
        }
        Client::builder()
            .api_id(cfg.api_id)
            .api_hash(cfg.api_hash.clone())
            .session(&path)
            .connect()
            .await?
    };

    if !cli.is_authorized().await? {
        sd.cancel();
        return Err(anyhow!("Helper session is not authorized"));
    }
    let me = cli.get_me().await?;
    let uname = me
        .username
        .as_deref()
        .map(|u| format!("@{u}"))
        .unwrap_or_default();
    let fname = me.first_name.as_deref().unwrap_or("Helper");
    println!("HELPER_VERIFY_OK user_id={} username={} name={}", me.id, uname, fname);
    sd.cancel();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helper_panel_regex_covers_all_actions() {
        for cb in [
            "owner_helpers",
            "helper_login_phone",
            "helper_login_string",
            "helper_login_cancel",
            "helper_otp_0",
            "helper_otp_9",
            "helper_otp_del",
            "helper_otp_submit",
            "helper_otp_resend",
            "helper_view_1234567",
            "helper_set_primary_1234567",
            "helper_toggle_1234567",
            "helper_check_1234567",
            "helper_sync_one_1234567",
            "helper_join_prompt_1234567",
            "helper_delete_ask_1234567",
            "helper_delete_confirm_1234567",
            "helper_toggle_failover",
            "helper_health_all",
            "helper_sync_groups",
        ] {
            assert!(HELPER_PANEL_RE.is_match(cb), "HELPER_PANEL_RE missed {cb}");
        }
        assert!(!HELPER_PANEL_RE.is_match("owner_stats"));
        assert!(!HELPER_PANEL_RE.is_match("helper_otp_12"));
    }

    #[test]
    fn masks_phone_numbers_without_leaking_middle_digits() {
        assert_eq!(mask_phone("+989123456789"), "+989****89");
        assert_eq!(mask_phone("12345"), "****");
    }
}
