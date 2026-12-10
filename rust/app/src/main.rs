mod bot_api;
mod config;
mod db;
mod emoji;
mod format;
mod handlers;
mod helpers;
mod markups;
mod media;
mod session_migrate;
mod state;
#[cfg(test)]
mod stress_tests;
mod telegram_helpers;
mod texts;

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use ferogram::{Client, update::Update};
use tgcalls::Calls;
use tokio::process::Command;
use tracing::{error, info, warn};

use crate::config::Config;
use crate::db::Database;
use crate::session_migrate::migrate_pyrogram_sqlite_if_needed;
use crate::state::AppState;
use crate::telegram_helpers::{monitor_voice_activity, sync_installed_groups_helpers};

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "-h" || a == "--help") {
        println!(
            "Spector MusicPlayerBot (Rust) v{}\nUsage: music-player-bot [--check | --login-helper | --verify-helper | --version]",
            env!("CARGO_PKG_VERSION")
        );
        return Ok(());
    }
    if args.iter().any(|a| a == "-V" || a == "--version") {
        println!("music-player-bot {} (ferogram + tgcalls)", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let check_only = args.iter().any(|a| a == "--check");
    let login_helper = args.iter().any(|a| a == "--login-helper");
    let verify_helper = args.iter().any(|a| a == "--verify-helper");

    let cfg = Config::load().context("Configuration error")?;
    cfg.ensure_runtime_dirs()?;

    if login_helper {
        return helpers::cli_interactive_helper_login(&cfg).await;
    }
    if verify_helper {
        return helpers::cli_verify_helper(&cfg).await;
    }
    if check_only {
        return run_preflight_check(&cfg).await;
    }

    run_bot(cfg).await
}

async fn run_preflight_check(cfg: &Config) -> Result<()> {
    info!(config = ?cfg, "Loaded configuration");

    for bin in ["yt-dlp", "ffmpeg", "ffprobe"] {
        let ver_arg = if bin == "yt-dlp" {
            "--version"
        } else {
            "-version"
        };
        let out = Command::new(bin)
            .arg(ver_arg)
            .output()
            .await
            .with_context(|| format!("Failed to invoke `{bin}`"))?;
        if !out.status.success() {
            return Err(anyhow!("`{bin}` exited with status {}", out.status));
        }
        let first_line = String::from_utf8_lossy(&out.stdout)
            .lines()
            .next()
            .unwrap_or("")
            .to_string();
        println!("OK binary {bin}: {first_line}");
    }

    let bot_migrated = migrate_pyrogram_sqlite_if_needed(
        &cfg.bot_sqlite_session_path(),
        &cfg.bot_ferogram_session_path(),
    )?;
    let helper_migrated = migrate_pyrogram_sqlite_if_needed(
        &cfg.helper_sqlite_session_path(),
        &cfg.helper_ferogram_session_path(),
    )?;

    let bot_sess = ferogram_session::PersistedSession::load(&cfg.bot_ferogram_session_path())
        .with_context(|| {
            format!(
                "Bot ferogram session missing at {}",
                cfg.bot_ferogram_session_path().display()
            )
        })?;
    println!(
        "OK bot session: home_dc={}, dcs={}, peers={}, newly_migrated={}",
        bot_sess.home_dc_id,
        bot_sess.dcs.len(),
        bot_sess.peers.len(),
        bot_migrated
    );

    if cfg.session_string.is_empty() {
        let helper_sess =
            ferogram_session::PersistedSession::load(&cfg.helper_ferogram_session_path())
                .with_context(|| {
                    format!(
                        "Helper ferogram session missing at {}",
                        cfg.helper_ferogram_session_path().display()
                    )
                })?;
        println!(
            "OK helper session: home_dc={}, dcs={}, peers={}, newly_migrated={}",
            helper_sess.home_dc_id,
            helper_sess.dcs.len(),
            helper_sess.peers.len(),
            helper_migrated
        );
    } else {
        println!("OK helper session: using configured SESSION_STRING");
    }

    let db = Database::connect(&cfg.mongo_db_uri).await?;
    db.ping().await?;
    let groups_count = db.count_groups().await?;
    let users_count = db.count_users().await?;
    println!("OK MongoDB MusicBotDB: groups={groups_count}, users={users_count}");

    Ok(())
}

async fn run_bot(cfg: Config) -> Result<()> {
    let _ = migrate_pyrogram_sqlite_if_needed(
        &cfg.bot_sqlite_session_path(),
        &cfg.bot_ferogram_session_path(),
    )?;
    let _ = migrate_pyrogram_sqlite_if_needed(
        &cfg.helper_sqlite_session_path(),
        &cfg.helper_ferogram_session_path(),
    )?;

    let db = Database::connect(&cfg.mongo_db_uri).await?;
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(45))
        .build()?;

    let (bot, bot_shutdown) = Client::builder()
        .api_id(cfg.api_id)
        .api_hash(cfg.api_hash.clone())
        .session(cfg.bot_ferogram_session_path())
        .connect()
        .await
        .context("Failed to connect bot client")?;

    if !bot.is_authorized().await? {
        bot.bot_sign_in(&cfg.bot_token)
            .await
            .context("Failed bot_sign_in")?;
    }

    let (assistant, helper_shutdown) = if !cfg.session_string.is_empty() {
        helpers::connect_helper_by_session_string(
            cfg.api_id,
            &cfg.api_hash,
            &cfg.session_string,
            Some(&cfg.helper_ferogram_session_path()),
        )
        .await
        .context("Failed to connect assistant via SESSION_STRING")?
    } else {
        Client::builder()
            .api_id(cfg.api_id)
            .api_hash(cfg.api_hash.clone())
            .session(cfg.helper_ferogram_session_path())
            .connect()
            .await
            .context("Failed to connect assistant client")?
    };

    if !assistant.is_authorized().await? {
        return Err(anyhow!(
            "Assistant account session is not authorized. Ensure sessions/HelperSession.ferogram.session or SESSION_STRING is valid."
        ));
    }

    let calls = Arc::new(Calls::new(assistant.clone()));
    let state = Arc::new(AppState::new(
        cfg,
        db,
        http,
        bot.clone(),
        assistant.clone(),
        calls.clone(),
    ));

    helpers::init_saved_helpers(&state, Some(helper_shutdown.clone())).await;

    let bot_me = state
        .bot_user()
        .await
        .ok_or_else(|| anyhow!("Could not fetch bot user identity"))?;
    let helper_me = state
        .helper_user()
        .await
        .ok_or_else(|| anyhow!("Could not fetch assistant user identity"))?;

    if let Ok(bot_full) = bot_api::get_me_bot_info(&state.http, &state.config.bot_token).await {
        let can_read_all = bot_full
            .get("can_read_all_group_messages")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let has_topics = bot_full
            .get("has_topics_enabled")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        info!(
            can_read_all_group_messages = can_read_all,
            has_topics_enabled = has_topics,
            "Verified bot account info"
        );
        if !can_read_all {
            warn!(
                "Bot privacy mode is active (can_read_all_group_messages=false); bot must be admin in groups to see plain Persian/English text commands."
            );
        }
    }

    let owner_premium = emoji::refresh_owner_premium_status(&state).await;
    info!(
        owner_premium_emojis = owner_premium,
        helpers_count = state.helpers.read().await.len(),
        "Configured custom emoji status"
    );

    info!(
        bot_id = bot_me.id,
        bot_username = ?bot_me.username,
        helper_id = helper_me.id,
        helper_username = ?helper_me.username,
        "BOT_STARTED & ASSISTANT_STARTED"
    );

    // Startup background tasks
    tokio::spawn(sync_installed_groups_helpers(state.clone()));
    tokio::spawn(monitor_voice_activity(state.clone()));
    let state_for_premium = state.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(1800)).await;
            let enabled = emoji::refresh_owner_premium_status(&state_for_premium).await;
            tracing::debug!(owner_premium_emojis = enabled, "Refreshed owner premium status");
        }
    });

    // Bot update loop
    let mut bot_stream = bot.stream_updates();
    let state_bot = state.clone();
    let bot_task = tokio::spawn(async move {
        while let Some(upd) = bot_stream.next().await {
            let st = state_bot.clone();
            match upd {
                Update::NewMessage(msg) => {
                    tokio::spawn(async move {
                        handlers::dispatch_message(&st, msg).await;
                    });
                }
                Update::CallbackQuery(query) => {
                    tokio::spawn(async move {
                        handlers::dispatch_callback(&st, query).await;
                    });
                }
                Update::ParticipantUpdate(p) => {
                    tokio::spawn(async move {
                        handlers::dispatch_participant(&st, p).await;
                    });
                }
                _ => {}
            }
        }
    });

    // Shutdown cleanly on Ctrl+C / SIGTERM
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {
            info!("Shutdown signal received");
        }
        res = bot_task => {
            if let Err(e) = res {
                error!("Bot update loop exited with error: {e}");
            } else {
                warn!("Bot update loop ended unexpectedly");
            }
        }
    }

    for slot in state.list_helper_runtimes().await {
        let _ = slot.calls.shutdown().await;
        let _ = slot.client.save_session().await;
        if let Some(sd) = slot.shutdown {
            sd.cancel();
        }
    }
    let _ = bot.save_session().await;
    bot_shutdown.cancel();
    helper_shutdown.cancel();
    Ok(())
}
