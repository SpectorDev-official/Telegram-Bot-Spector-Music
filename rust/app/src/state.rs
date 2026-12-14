use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use crate::bot_api::ReplyTarget;
use crate::cinema::{CachedCinemaDetail, CinemaGenre, CinemaSearchCache, CinemaStreamRequest};
use crate::config::Config;
use crate::db::{CinemaCacheEntry, CinemaPlaybackMeta, Database, MediaCacheEntry};
use crate::media::SearchTrack;
use ferogram::{ShutdownToken, tl};
use tokio::sync::{Mutex, Notify, OwnedSemaphorePermit, RwLock, Semaphore};

/// RAII wrapper holding one global video-VC admission permit.
/// Releasing or dropping every reference returns the slot immediately.
#[derive(Debug)]
pub struct VideoPermitSlot {
    permit: std::sync::Mutex<Option<OwnedSemaphorePermit>>,
}

impl VideoPermitSlot {
    pub fn new(permit: OwnedSemaphorePermit) -> Arc<Self> {
        Arc::new(Self {
            permit: std::sync::Mutex::new(Some(permit)),
        })
    }

    pub fn release(&self) {
        if let Ok(mut guard) = self.permit.lock() {
            guard.take();
        }
    }
}

#[derive(Debug)]
pub struct SingleflightSlot<T> {
    pub notify: Notify,
    pub outcome: Mutex<Option<Result<T, String>>>,
}

#[derive(Debug)]
pub struct SingleflightCache<T> {
    inflight: Mutex<HashMap<String, Arc<SingleflightSlot<T>>>>,
}

impl<T> Default for SingleflightCache<T> {
    fn default() -> Self {
        Self::new()
    }
}

struct InflightCleanupGuard<'a, T> {
    map: &'a Mutex<HashMap<String, Arc<SingleflightSlot<T>>>>,
    key: String,
    slot: Arc<SingleflightSlot<T>>,
    completed: bool,
}

impl<T> Drop for InflightCleanupGuard<'_, T> {
    fn drop(&mut self) {
        if self.completed {
            return;
        }
        let map = self.map;
        let slot = self.slot.clone();
        let key = std::mem::take(&mut self.key);
        if let Ok(mut guard) = map.try_lock()
            && let Some(cur) = guard.get(&key)
            && Arc::ptr_eq(cur, &slot)
        {
            guard.remove(&key);
        }
        if let Ok(mut out) = slot.outcome.try_lock()
            && out.is_none()
        {
            *out = Some(Err(String::from("عملیات لغو شد")));
        }
        slot.notify.notify_waiters();
    }
}

impl<T> SingleflightCache<T> {
    pub fn new() -> Self {
        Self {
            inflight: Mutex::new(HashMap::new()),
        }
    }
}

impl<T: Clone> SingleflightCache<T> {

    #[cfg(test)]
    pub async fn active_count(&self) -> usize {
        self.inflight.lock().await.len()
    }

    pub async fn run<F, Fut>(&self, key: &str, producer: F) -> Result<T, String>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = Result<T, String>>,
    {
        let (slot, is_leader) = {
            let mut map = self.inflight.lock().await;
            if let Some(existing) = map.get(key) {
                (existing.clone(), false)
            } else {
                let created = Arc::new(SingleflightSlot {
                    notify: Notify::new(),
                    outcome: Mutex::new(None),
                });
                map.insert(key.to_string(), created.clone());
                (created, true)
            }
        };

        if !is_leader {
            loop {
                let notified = slot.notify.notified();
                if let Some(res) = slot.outcome.lock().await.clone() {
                    return res;
                }
                notified.await;
            }
        }

        let mut guard = InflightCleanupGuard {
            map: &self.inflight,
            key: key.to_string(),
            slot: slot.clone(),
            completed: false,
        };

        let result = producer().await;
        {
            *slot.outcome.lock().await = Some(result.clone());
        }
        {
            let mut map = self.inflight.lock().await;
            if let Some(cur) = map.get(key)
                && Arc::ptr_eq(cur, &slot)
            {
                map.remove(key);
            }
        }
        guard.completed = true;
        slot.notify.notify_waiters();
        result
    }
}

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
    pub cinema_meta: Option<CinemaPlaybackMeta>,
    pub video_permit: Option<Arc<VideoPermitSlot>>,
}

impl PlaybackState {
    pub fn release_video_permit(&self) {
        if let Some(slot) = &self.video_permit {
            slot.release();
        }
    }

    pub fn clone_for_replay(&self) -> Self {
        let mut cloned = self.clone();
        cloned.video_permit = None;
        cloned
    }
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
    SetCacheChannel { reply: ReplyTarget },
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
    pub cinema_relay_token: RwLock<Option<String>>,
    pub cinema_reg_lock: Mutex<()>,
    pub cinema_search_cache: RwLock<HashMap<String, CinemaSearchCache>>,
    pub cinema_detail_cache: RwLock<HashMap<String, CachedCinemaDetail>>,
    pub cinema_genres_cache: RwLock<Option<(Instant, Vec<CinemaGenre>)>>,
    pub cinema_stream_reqs: RwLock<HashMap<String, CinemaStreamRequest>>,
    pub cinema_stream_sigs: RwLock<HashMap<String, String>>,
    pub direct_host_reach_cache: RwLock<HashMap<String, (Instant, bool)>>,
    pub stream_proxy: tokio::sync::OnceCell<Arc<crate::stream_proxy::StreamProxy>>,
    pub video_vc_semaphore: Arc<Semaphore>,
    pub media_job_semaphore: Arc<Semaphore>,
    pub cinema_cache_inflight: SingleflightCache<CinemaCacheEntry>,
    pub media_cache_inflight: SingleflightCache<MediaCacheEntry>,
    pub archive_chat_override: RwLock<Option<Option<i64>>>,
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
        let video_vc_semaphore = Arc::new(Semaphore::new(config.max_concurrent_video_vc.max(1)));
        let media_job_semaphore = Arc::new(Semaphore::new(config.max_concurrent_media_jobs.max(1)));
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
            cinema_relay_token: RwLock::new(None),
            cinema_reg_lock: Mutex::new(()),
            cinema_search_cache: RwLock::new(HashMap::new()),
            cinema_detail_cache: RwLock::new(HashMap::new()),
            cinema_genres_cache: RwLock::new(None),
            cinema_stream_reqs: RwLock::new(HashMap::new()),
            cinema_stream_sigs: RwLock::new(HashMap::new()),
            direct_host_reach_cache: RwLock::new(HashMap::new()),
            stream_proxy: tokio::sync::OnceCell::new(),
            video_vc_semaphore,
            media_job_semaphore,
            cinema_cache_inflight: SingleflightCache::new(),
            media_cache_inflight: SingleflightCache::new(),
            archive_chat_override: RwLock::new(None),
        }
    }

    /// Tries to reserve one global video VC slot without blocking callers.
    pub fn try_acquire_video_permit(&self) -> Option<Arc<VideoPermitSlot>> {
        self.video_vc_semaphore
            .clone()
            .try_acquire_owned()
            .ok()
            .map(VideoPermitSlot::new)
    }

    pub fn video_vc_limits(&self) -> (usize, usize) {
        let max = self.config.max_concurrent_video_vc.max(1);
        let available = self.video_vc_semaphore.available_permits().min(max);
        (max.saturating_sub(available), max)
    }

    /// Coalesces concurrent requests for the same cinema cache key so only one task
    /// downloads and uploads the media while all concurrent callers await its result.
    pub async fn coalesce_cinema_cache<F, Fut>(
        &self,
        key: &str,
        producer: F,
    ) -> Result<CinemaCacheEntry, String>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = Result<CinemaCacheEntry, String>>,
    {
        self.cinema_cache_inflight.run(key, producer).await
    }

    pub async fn coalesce_media_cache<F, Fut>(
        &self,
        key: &str,
        producer: F,
    ) -> Result<MediaCacheEntry, String>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = Result<MediaCacheEntry, String>>,
    {
        self.media_cache_inflight.run(key, producer).await
    }

    pub async fn refresh_archive_chat_override(&self) {
        let val = self
            .db
            .get_media_cache_settings()
            .await
            .ok()
            .and_then(|s| s.archive_chat_id);
        *self.archive_chat_override.write().await = Some(val);
    }

    pub async fn set_archive_chat_override_cached(&self, val: Option<i64>) {
        *self.archive_chat_override.write().await = Some(val);
    }

    /// Returns active Telegram archive channel ID: DB override if configured (including explicit 0),
    /// otherwise `.env` `CINEMA_CACHE_CHAT_ID`.
    pub async fn effective_cache_chat_id(&self) -> i64 {
        if let Some(cached) = *self.archive_chat_override.read().await {
            return resolve_archive_chat_id(cached, self.config.cinema_cache_chat_id);
        }
        let val = self
            .db
            .get_media_cache_settings()
            .await
            .ok()
            .and_then(|s| s.archive_chat_id);
        *self.archive_chat_override.write().await = Some(val);
        resolve_archive_chat_id(val, self.config.cinema_cache_chat_id)
    }

    /// Evicts oldest entries across ephemeral caches if memory approaches high watermarks.
    pub async fn prune_ephemeral_caches(&self) {
        {
            let mut sc = self.search_cache.write().await;
            prune_by_timestamp(&mut sc, 2048, |v| v.created_unix);
        }
        {
            let mut sel = self.selection_cache.write().await;
            prune_by_timestamp(&mut sel, 2048, |v| v.created_unix);
        }
        {
            let mut cs = self.cinema_search_cache.write().await;
            prune_by_timestamp(&mut cs, 2048, |v| v.created_unix);
        }
        {
            let mut cr = self.cinema_stream_reqs.write().await;
            prune_by_timestamp(&mut cr, 2048, |v| v.created_unix);
        }
        {
            let mut cd = self.cinema_detail_cache.write().await;
            if cd.len() > 1024 {
                let mut pairs: Vec<(String, Instant)> =
                    cd.iter().map(|(k, v)| (k.clone(), v.fetched_at)).collect();
                pairs.sort_by_key(|(_, ts)| *ts);
                let remove_n = pairs.len().saturating_sub(768);
                for (k, _) in pairs.into_iter().take(remove_n) {
                    cd.remove(&k);
                }
            }
        }
        {
            let mut sigs = self.cinema_stream_sigs.write().await;
            if sigs.len() > 4096 {
                sigs.clear();
            }
        }
        {
            let mut reach = self.direct_host_reach_cache.write().await;
            if reach.len() > 1024 {
                reach.retain(|_, (ts, _)| ts.elapsed().as_secs() < 300);
            }
        }
        {
            let active_ids: HashSet<i64> = {
                self.current_playing.read().await.keys().copied().collect()
            };
            let mut locks = self.chat_locks.lock().await;
            if locks.len() > 4096 {
                locks.retain(|cid, l| active_ids.contains(cid) || Arc::strong_count(l) > 1);
            }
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

/// Resolves active Telegram archive channel ID from an optional DB override (`None` = use `.env`,
/// `Some(0)` = explicitly disabled, `Some(neg_id)` = custom archive channel).
pub fn resolve_archive_chat_id(db_override: Option<i64>, env_fallback: i64) -> i64 {
    db_override.unwrap_or(env_fallback)
}

pub fn now_unix_f64() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

pub(crate) fn prune_by_timestamp<K, V, F>(map: &mut HashMap<K, V>, max_len: usize, ts_fn: F)
where
    K: Eq + std::hash::Hash + Clone,
    F: Fn(&V) -> f64,
{
    if map.len() <= max_len {
        return;
    }
    let keep = (max_len * 3) / 4;
    let remove_n = map.len().saturating_sub(keep);
    let mut entries: Vec<(K, f64)> = map.iter().map(|(k, v)| (k.clone(), ts_fn(v))).collect();
    entries.sort_by(|(_, a), (_, b)| a.total_cmp(b));
    for (k, _) in entries.into_iter().take(remove_n) {
        map.remove(&k);
    }
}
