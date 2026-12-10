use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use crate::bot_api::ReplyTarget;
use crate::config::Config;
use crate::db::Database;
use crate::media::SearchTrack;
use ferogram::{ShutdownToken, tl};
use tokio::sync::{Mutex, RwLock};

#[derive(Debug, Clone)]
pub struct TelegramFileSource {
    pub chat_id: i64,
    pub message_id: i32,
}

#[derive(Debug, Clone)]
pub struct PlaybackState {
    pub path: String,
    pub title: String,
    pub duration: i64,
    pub size_str: String,
    pub started_at: Instant,
    pub start_unix: f64,
    pub offset: i64,
    pub panel_msg_id: Option<i32>,
    pub panel_collapsed: bool,
    pub panel_heading: String,
    pub panel_source_label: String,
    pub panel_source_value: String,
    pub panel_requester_html: String,
    pub helper_id: i64,
    pub is_muted: bool,
    pub is_paused: bool,
    pub volume: i32,
    pub speed: f64,
    pub is_looping: bool,
    pub requester_id: Option<i64>,
    pub run_id: u64,
    pub has_video: bool,
    pub download_url: Option<String>,
    pub telegram_source: Option<TelegramFileSource>,
    pub legacy_file_id: Option<String>,
    pub platform_label: String,
    pub suppress_end_until: f64,
}

#[derive(Debug, Clone)]
pub struct SearchCacheEntry {
    pub results: Vec<SearchTrack>,
    pub requester: i64,
    pub trigger_msg_id: i32,
    pub thread_id: Option<i32>,
    pub index: usize,
    pub created_unix: f64,
}

#[derive(Debug, Clone)]
pub struct SelectionEntry {
    pub query: String,
    pub user_id: i64,
    pub trigger_msg_id: i32,
    pub thread_id: Option<i32>,
    pub created_unix: f64,
}

#[derive(Debug, Clone)]
pub struct SetupCoverEntry {
    pub media_type: String, // "photo" | "animation"
    pub local_path: PathBuf,
}

#[derive(Debug, Clone)]
pub struct PanelMeta {
    pub owner_id: i64,
    pub reply: ReplyTarget,
}

#[derive(Debug, Clone)]
pub enum OwnerInputState {
    BroadcastMsgPv,
    BroadcastMsgGroup,
    BroadcastFwdPv,
    BroadcastFwdGroup,
    AddOwner,
    AddVice,
    AddSudo,
    SetMinMember,
    SetLimitCount,
    AddFsubChannel { reply: ReplyTarget },
    EditFsub { index: usize, reply: ReplyTarget },
    ReportToOwner,
    HelperJoinGroup { helper_id: i64, panel_msg_id: i32 },
}

#[derive(Clone)]
pub struct HelperRuntime {
    pub user_id: i64,
    pub user: tl::types::User,
    pub client: ferogram::Client,
    pub calls: Arc<tgcalls::Calls>,
    pub shutdown: Option<ShutdownToken>,
    #[allow(dead_code)]
    pub session_file: String,
}

#[allow(clippy::enum_variant_names)]
pub enum HelperLoginStage {
    AwaitingPhone,
    AwaitingCode {
        phone: String,
        token: ferogram::LoginToken,
        entered_digits: String,
    },
    AwaitingPassword {
        phone_masked: Option<String>,
        pw_token: Box<ferogram::PasswordToken>,
    },
    AwaitingSessionString,
}

pub struct PendingHelperLogin {
    pub panel_chat_id: i64,
    pub panel_msg_id: i32,
    pub stage: HelperLoginStage,
    pub client: Option<ferogram::Client>,
    pub shutdown: Option<ShutdownToken>,
    pub session_path: Option<PathBuf>,
}

pub struct AppState {
    pub config: Config,
    pub db: Database,
    pub http: reqwest::Client,
    pub bot: ferogram::Client,
    pub assistant: ferogram::Client,
    pub calls: Arc<tgcalls::Calls>,
    pub bot_me: RwLock<Option<tl::types::User>>,
    pub helper_me: RwLock<Option<tl::types::User>>,
    pub helpers: RwLock<HashMap<i64, HelperRuntime>>,
    pub primary_helper_id: RwLock<i64>,
    pub helper_login_flows: Mutex<HashMap<i64, PendingHelperLogin>>,
    pub current_playing: RwLock<HashMap<i64, PlaybackState>>,
    pub replay_cache: RwLock<HashMap<i64, PlaybackState>>,
    pub setup_cache: RwLock<HashMap<String, SetupCoverEntry>>,
    pub search_cache: RwLock<HashMap<String, SearchCacheEntry>>,
    pub selection_cache: RwLock<HashMap<String, SelectionEntry>>,
    pub owner_input_states: RwLock<HashMap<i64, OwnerInputState>>,
    pub call_tokens: RwLock<HashMap<i64, u64>>,
    pub panel_requesters: RwLock<HashMap<(i64, i32), PanelMeta>>,
    pub answered_callbacks: Mutex<HashSet<i64>>,
    pub chat_locks: Mutex<HashMap<i64, Arc<Mutex<()>>>>,
}

impl AppState {
    pub fn new(
        config: Config,
        db: Database,
        http: reqwest::Client,
        bot: ferogram::Client,
        assistant: ferogram::Client,
        calls: Arc<tgcalls::Calls>,
    ) -> Self {
        Self {
            config,
            db,
            http,
            bot,
            assistant,
            calls,
            bot_me: RwLock::new(None),
            helper_me: RwLock::new(None),
            helpers: RwLock::new(HashMap::new()),
            primary_helper_id: RwLock::new(0),
            helper_login_flows: Mutex::new(HashMap::new()),
            current_playing: RwLock::new(HashMap::new()),
            replay_cache: RwLock::new(HashMap::new()),
            setup_cache: RwLock::new(HashMap::new()),
            search_cache: RwLock::new(HashMap::new()),
            selection_cache: RwLock::new(HashMap::new()),
            owner_input_states: RwLock::new(HashMap::new()),
            call_tokens: RwLock::new(HashMap::new()),
            panel_requesters: RwLock::new(HashMap::new()),
            answered_callbacks: Mutex::new(HashSet::new()),
            chat_locks: Mutex::new(HashMap::new()),
        }
    }

    pub async fn chat_lock(&self, chat_id: i64) -> Arc<Mutex<()>> {
        let mut locks = self.chat_locks.lock().await;
        locks
            .entry(chat_id)
            .or_insert_with(|| Arc::new(Mutex::new(())))
            .clone()
    }

    pub async fn mark_callback_answered(&self, query_id: i64) {
        let mut set = self.answered_callbacks.lock().await;
        if set.len() >= 1024 {
            set.clear();
        }
        set.insert(query_id);
    }

    pub async fn is_callback_answered(&self, query_id: i64) -> bool {
        self.answered_callbacks.lock().await.contains(&query_id)
    }

    pub async fn bot_user(&self) -> Option<tl::types::User> {
        if let Some(u) = self.bot_me.read().await.clone() {
            return Some(u);
        }
        if let Ok(u) = self.bot.get_me().await {
            *self.bot_me.write().await = Some(u.clone());
            return Some(u);
        }
        None
    }

    pub async fn helper_user(&self) -> Option<tl::types::User> {
        let primary_id = *self.primary_helper_id.read().await;
        if primary_id != 0
            && let Some(slot) = self.helpers.read().await.get(&primary_id)
        {
            return Some(slot.user.clone());
        }
        if let Some(slot) = self.helpers.read().await.values().next() {
            return Some(slot.user.clone());
        }
        if let Some(u) = self.helper_me.read().await.clone() {
            return Some(u);
        }
        if let Ok(u) = self.assistant.get_me().await {
            *self.helper_me.write().await = Some(u.clone());
            return Some(u);
        }
        None
    }

    pub async fn register_helper(&self, runtime: HelperRuntime, make_primary: bool) {
        let uid = runtime.user_id;
        let user = runtime.user.clone();
        self.helpers.write().await.insert(uid, runtime);
        let cur_primary = *self.primary_helper_id.read().await;
        if make_primary || cur_primary == 0 {
            *self.primary_helper_id.write().await = uid;
            *self.helper_me.write().await = Some(user);
        }
    }

    pub async fn set_active_primary_helper(&self, helper_id: i64) -> bool {
        let user_opt = { self.helpers.read().await.get(&helper_id).map(|h| h.user.clone()) };
        let Some(u) = user_opt else {
            return false;
        };
        *self.primary_helper_id.write().await = helper_id;
        *self.helper_me.write().await = Some(u);
        true
    }

    pub async fn remove_helper_runtime(&self, helper_id: i64) -> Option<HelperRuntime> {
        let removed = self.helpers.write().await.remove(&helper_id);
        if let Some(ref slot) = removed {
            let calls = slot.calls.clone();
            tokio::spawn(async move {
                let _ = calls.shutdown().await;
            });
            if let Some(ref tok) = slot.shutdown {
                tok.cancel();
            }
        }
        if *self.primary_helper_id.read().await == helper_id {
            let next = {
                self.helpers
                    .read()
                    .await
                    .values()
                    .next()
                    .map(|h| (h.user_id, h.user.clone()))
            };
            if let Some((nid, nu)) = next {
                *self.primary_helper_id.write().await = nid;
                *self.helper_me.write().await = Some(nu);
            } else {
                *self.primary_helper_id.write().await = 0;
            }
        }
        removed
    }

    pub async fn get_helper_runtime(&self, helper_id: i64) -> Option<HelperRuntime> {
        self.helpers.read().await.get(&helper_id).cloned()
    }

    pub async fn list_helper_runtimes(&self) -> Vec<HelperRuntime> {
        self.helpers.read().await.values().cloned().collect()
    }

    /// Resolves the active helper runtime (specific `preferred_id` -> `primary_helper_id` -> any connected helper -> legacy fallback).
    pub async fn resolve_helper_slot(&self, preferred_id: Option<i64>) -> Option<HelperRuntime> {
        {
            let map = self.helpers.read().await;
            if let Some(pid) = preferred_id
                && let Some(slot) = map.get(&pid)
            {
                return Some(slot.clone());
            }
            let primary = *self.primary_helper_id.read().await;
            if primary != 0
                && let Some(slot) = map.get(&primary)
            {
                return Some(slot.clone());
            }
            if let Some(slot) = map.values().next() {
                return Some(slot.clone());
            }
        }
        let user = self.helper_user().await?;
        Some(HelperRuntime {
            user_id: user.id,
            user,
            client: self.assistant.clone(),
            calls: self.calls.clone(),
            shutdown: None,
            session_file: String::from("HelperSession.ferogram.session"),
        })
    }

    /// Resolves the helper runtime that owns `chat_id` (active playback helper -> group's `preferred_helper_id` -> primary helper).
    pub async fn resolve_helper_for_chat(&self, chat_id: i64) -> Option<HelperRuntime> {
        let active_hid = {
            self.current_playing
                .read()
                .await
                .get(&chat_id)
                .map(|p| p.helper_id)
                .filter(|&id| id != 0)
        };
        if active_hid.is_some() {
            return self.resolve_helper_slot(active_hid).await;
        }
        let pref = self
            .db
            .get_group(chat_id)
            .await
            .ok()
            .flatten()
            .and_then(|g| g.preferred_helper_id);
        self.resolve_helper_slot(pref).await
    }

    pub async fn calls_for_chat(&self, chat_id: i64) -> Arc<tgcalls::Calls> {
        self.resolve_helper_for_chat(chat_id)
            .await
            .map(|h| h.calls)
            .unwrap_or_else(|| self.calls.clone())
    }

    pub async fn find_failover_helper(&self, excluded_ids: &[i64]) -> Option<HelperRuntime> {
        let map = self.helpers.read().await;
        let primary = *self.primary_helper_id.read().await;
        if primary != 0
            && !excluded_ids.contains(&primary)
            && let Some(slot) = map.get(&primary)
        {
            return Some(slot.clone());
        }
        let mut candidates: Vec<&HelperRuntime> = map
            .values()
            .filter(|h| !excluded_ids.contains(&h.user_id))
            .collect();
        candidates.sort_by_key(|h| h.user_id);
        candidates.first().map(|&h| h.clone())
    }
}

pub fn now_unix_f64() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}
