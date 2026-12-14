mod bot_api;
mod cinema;
mod config;
mod db;
mod emoji;
mod format;
mod handlers;
mod helpers;
mod markups;
mod media;
mod media_delivery;
mod session_migrate;
mod state;
mod stream_proxy;
#[cfg(test)]
mod stress_tests;
mod sub_pipe;
mod telegram_helpers;
mod texts;
mod universal_dl;

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use ferogram::{Client, update::Update};
use tokio::process::Command;
use tracing::{error, info, warn};

use crate::config::Config;
use crate::db::Database;
use crate::session_migrate::migrate_pyrogram_sqlite_if_needed;
use crate::state::AppState;
use crate::telegram_helpers::{monitor_voice_activity, sync_installed_groups_helpers};

#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if sub_pipe::should_run_sub_video_pipe(&args) {
        return sub_pipe::run_sub_video_pipe(&args).await;
    }

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    if args.iter().any(|a| a == "-h" || a == "--help") {
        println!(
            "Spector MusicPlayerBot (Rust) v{}\nUsage: music-player-bot [--check | --verify-upload | --login-helper | --verify-helper | --version]",
            env!("CARGO_PKG_VERSION")
        );
        return Ok(());
    }
    if args.iter().any(|a| a == "-V" || a == "--version") {
        println!("music-player-bot {} (ferogram + tgcalls)", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let check_only = args.iter().any(|a| a == "--check");
    let verify_upload = args.iter().any(|a| a == "--verify-upload");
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
    if verify_upload {
        return run_verify_upload(&cfg).await;
    }

    run_bot(cfg).await
}

async fn run_verify_upload(cfg: &Config) -> Result<()> {
    use ferogram::{ForwardOptions, InputMessage, tl};

    let _ = migrate_pyrogram_sqlite_if_needed(
        &cfg.bot_sqlite_session_path(),
        &cfg.bot_ferogram_session_path(),
    )?;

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

    let tmp_dir = std::env::temp_dir().join(format!("sp_upload_verify_{}", std::process::id()));
    tokio::fs::create_dir_all(&tmp_dir).await?;
    let video_path = tmp_dir.join("verify_stream.mp4");
    let thumb_path = tmp_dir.join("verify_thumb.jpg");

    // Generate an >10.5 MB MP4 so ferogram exercises its disk-streaming multi-worker uploader (`upload_streaming_pipelined`).
    let gen_v = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=1280x720:rate=24:duration=8",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=8",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-b:v",
            "22000k",
            "-minrate",
            "22000k",
            "-maxrate",
            "24000k",
            "-bufsize",
            "12000k",
            "-c:a",
            "aac",
            "-movflags",
            "+faststart",
        ])
        .arg(&video_path)
        .status()
        .await?;
    if !gen_v.success() {
        let _ = std::fs::remove_dir_all(&tmp_dir);
        return Err(anyhow!("ffmpeg failed to generate test mp4"));
    }

    let gen_t = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=navy:s=320x180:d=1",
            "-frames:v",
            "1",
        ])
        .arg(&thumb_path)
        .status()
        .await?;
    if !gen_t.success() {
        let _ = std::fs::remove_dir_all(&tmp_dir);
        return Err(anyhow!("ffmpeg failed to generate test jpg"));
    }

    let size_bytes = tokio::fs::metadata(&video_path).await?.len();
    let started = std::time::Instant::now();
    let thumb_uploaded = bot.upload_file(&thumb_path).await?;
    let uploaded = bot
        .upload_file(&video_path)
        .await
        .context("upload_file failed")?
        .duration(8.0)
        .dimensions(1280, 720);
    let media = uploaded.as_auto_media_with_thumbnail(Some(&thumb_uploaded));
    let input = InputMessage::html("<b>تست اتصال واقعی آپلود جریانی تلگرام</b>");

    let sent = bot
        .send_file(cfg.log_group_id, media, &input)
        .await
        .context("send_file failed")?;
    let upload_elapsed = started.elapsed().as_secs_f64();

    let doc = sent.document().context("sent message has no Document")?;
    let streaming_flag = doc.raw.attributes.iter().any(|a| {
        matches!(
            a,
            tl::enums::DocumentAttribute::Video(v) if v.supports_streaming
        )
    });

    let fwd_started = std::time::Instant::now();
    let fwd_opts = ForwardOptions {
        drop_author: true,
        ..Default::default()
    };
    let copied = bot
        .forward_messages(cfg.log_group_id, &[sent.id()], cfg.log_group_id, fwd_opts)
        .await
        .context("forward_messages drop_author cache-hit failed")?;
    let copy_elapsed = fwd_started.elapsed().as_secs_f64();
    let copied_id = copied.first().map(|m| m.id()).unwrap_or(0);

    println!(
        "OK LIVE_UPLOAD_VERIFIED: size_mb={:.2}, upload_secs={:.2}, streaming_attr={}, doc_id={}, msg_id={}, forward_copy_id={}, forward_secs={:.2}",
        size_bytes as f64 / (1024.0 * 1024.0),
        upload_elapsed,
        streaming_flag,
        doc.id(),
        sent.id(),
        copied_id,
        copy_elapsed
    );

    let mut del_ids = vec![sent.id()];
    if copied_id > 0 {
        del_ids.push(copied_id);
    }
    telegram_helpers::delete_chat_messages(&bot, cfg.log_group_id, &del_ids).await;
    let _ = bot.save_session().await;
    bot_shutdown.cancel();
    let _ = std::fs::remove_dir_all(&tmp_dir);
    Ok(())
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

    let calls = Arc::new(cfg.build_calls(assistant.clone()));
    let state = Arc::new(AppState::new(
        cfg,
        db,
        http,
        bot.clone(),
        assistant.clone(),
        calls.clone(),
    ));
    state.refresh_archive_chat_override().await;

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
            state_for_premium.prune_ephemeral_caches().await;
            tracing::debug!(owner_premium_emojis = enabled, "Refreshed owner premium status and pruned caches");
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
