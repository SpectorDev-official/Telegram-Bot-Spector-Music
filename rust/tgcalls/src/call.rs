use std::collections::HashMap;
use std::sync::{Arc, Mutex, Once};
use std::time::{Duration, Instant};

use ferogram::tl;
use ntgcalls::{
    CallType, ConnectionInfo, ConnectionMode, ConnectionState, FrameData, MediaDescription,
    MediaSegmentPartStatus, NTgCalls, SsrcGroup, StreamDevice, StreamMode, StreamType,
    VideoDescription,
};
use tokio::sync::oneshot;
use tracing::{debug, info, warn};

use crate::{error::TgCallsError, signaling};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallState {
    Idle,
    Joining,
    Joined,
    Leaving,
}

/// Filled by `join()` right before `connect()`, drained by the
/// `on_connection_change` callback once the state leaves `Connecting`.
type ConnectSlot = Arc<Mutex<Option<oneshot::Sender<Result<(), ntgcalls::Error>>>>>;

const JOIN_MAX_RETRIES: u32 = 2;
const JOIN_MAX_RPC_RETRIES: u32 = 3;
const JOIN_RETRY_BASE_DELAY: Duration = Duration::from_secs(1);
const NEW_CALL_SETTLE_DELAY: Duration = Duration::from_millis(750);
const REJOIN_LEFT_MATCH_WINDOW: Duration = Duration::from_secs(20);
const REJOIN_STALE_LEFT_GRACE: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SelfLeftDecision {
    IgnoreStaleSsrc,
    ConfirmWithServer,
    ProcessLeft,
}

fn extract_local_ssrc(params_json: &str) -> Option<i32> {
    let val: serde_json::Value = serde_json::from_str(params_json).ok()?;
    let raw = val.get("ssrc")?;
    raw.as_i64()
        .map(|n| n as i32)
        .or_else(|| raw.as_u64().map(|n| n as u32 as i32))
}

fn decide_self_left(
    local_ssrc: Option<i32>,
    event_source: i32,
    rejoin_grace_until: Option<Instant>,
    now: Instant,
) -> SelfLeftDecision {
    if let Some(active) = local_ssrc {
        if event_source != 0 && event_source != active {
            return SelfLeftDecision::IgnoreStaleSsrc;
        }
    }
    if rejoin_grace_until.is_some_and(|deadline| now < deadline) {
        return SelfLeftDecision::ConfirmWithServer;
    }
    SelfLeftDecision::ProcessLeft
}

fn has_active_self_participant(
    participants: &[tl::types::GroupCallParticipant],
    local_ssrc: Option<i32>,
) -> bool {
    participants.iter().any(|p| {
        p.is_self
            && !p.left
            && match local_ssrc {
                Some(active) if p.source != 0 => p.source == active,
                _ => true,
            }
    })
}

fn summarize_transport(transport_json: &str) -> String {
    let Ok(val) = serde_json::from_str::<serde_json::Value>(transport_json) else {
        return format!("non-json ({} bytes)", transport_json.len());
    };
    let root_keys: Vec<&str> = val
        .as_object()
        .map(|m| m.keys().map(String::as_str).collect())
        .unwrap_or_default();
    let tr = val.get("transport").unwrap_or(&val);
    let mut parts = Vec::new();
    if let Some(cands) = tr.get("candidates").and_then(|c| c.as_array()) {
        for c in cands.iter().take(8) {
            let ip = c.get("ip").and_then(|v| v.as_str()).unwrap_or("?");
            let port_str = c
                .get("port")
                .and_then(|v| {
                    v.as_str()
                        .map(str::to_string)
                        .or_else(|| v.as_u64().map(|n| n.to_string()))
                })
                .unwrap_or_else(|| String::from("?"));
            let proto = c.get("protocol").and_then(|v| v.as_str()).unwrap_or("?");
            let ctype = c.get("type").and_then(|v| v.as_str()).unwrap_or("?");
            parts.push(format!("{proto}:{ip}:{port_str}({ctype})"));
        }
    }
    let stream = val.get("stream").or_else(|| tr.get("stream"));
    format!("keys={root_keys:?}, stream={stream:?}, candidates={parts:?}")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParticipantAction {
    Joined,
    Left,
    Updated,
}

/// Everything a client might want to react to about this call, beyond the
/// return values of `Call`'s own methods.
#[derive(Debug, Clone)]
pub enum CallEvent {
    /// A stream (or a recording target) reached EOF.
    StreamEnded(StreamType, StreamDevice),
    /// A participant joined, left, or changed state (mute, video, etc).
    ParticipantUpdate {
        user_id: i64,
        action: ParticipantAction,
        is_self: bool,
    },
    /// You were removed from (or otherwise left) the call without calling
    /// `leave()` yourself. `Call`'s state is already reset to `Idle` by
    /// the time this fires.
    Left,
    /// The voice chat was ended for everyone.
    Ended,
}

type EventHandler = Arc<dyn Fn(CallEvent) + Send + Sync>;

fn participant_action(p: &tl::types::GroupCallParticipant) -> ParticipantAction {
    if p.just_joined {
        ParticipantAction::Joined
    } else if p.left {
        ParticipantAction::Left
    } else {
        ParticipantAction::Updated
    }
}

#[derive(Default, Clone)]
struct VideoSubs {
    camera_endpoint: Option<String>,
    presentation_endpoint: Option<String>,
}

#[derive(Clone, Copy)]
enum VideoKind {
    Camera,
    Presentation,
}

pub struct Call {
    client: ferogram::Client,
    chat_id: i64,
    ntg: NTgCalls,
    connect_slot: ConnectSlot,
    state: CallState,
    active_call: Option<ferogram::tl::enums::InputGroupCall>,
    local_ssrc: Option<i32>,
    last_left_call: Option<(i64, Instant)>,
    rejoin_grace_until: Option<Instant>,
    presentation_active: bool,
    video_stopped: bool,
    video_subs: Arc<Mutex<HashMap<i64, VideoSubs>>>,
    event_handler: Option<EventHandler>,
}

/// Whether a join() failure looks transient and worth retrying: flood
/// waits, inter-DC / RPC 500 call routing errors, timeouts, and Telegram's
/// internal (-500) errors. Anything else (bad chat, no active call, auth
/// issues) fails fast instead.
fn is_transient_message(upper: &str) -> bool {
    upper.contains("FLOOD_WAIT")
        || upper.contains("TIMEOUT")
        || upper.contains("RPC 500")
        || upper.contains("-500")
        || upper.contains("INTERDC_")
        || upper.contains("INTERNAL")
        || upper.contains("GROUPCALL_ADD_PARTICIPANTS_FAILED")
        || upper.contains("CONNECTION")
}

fn is_transient(err: &TgCallsError) -> bool {
    if !matches!(err, TgCallsError::Ferogram(_) | TgCallsError::NtgCalls(_)) {
        return false;
    }
    is_transient_message(&err.to_string().to_uppercase())
}

fn max_retries_for_message(upper: &str) -> u32 {
    if upper.contains("INTERDC_") || upper.contains("RPC 500") || upper.contains("INTERNAL") {
        JOIN_MAX_RPC_RETRIES
    } else {
        JOIN_MAX_RETRIES
    }
}

fn max_retries_for(err: &TgCallsError) -> u32 {
    max_retries_for_message(&err.to_string().to_uppercase())
}

pub(crate) fn peer_user_id(peer: &tl::enums::Peer) -> Option<i64> {
    match peer {
        tl::enums::Peer::User(u) => Some(u.user_id),
        _ => None,
    }
}

/// Pulls `(endpoint, ssrc_groups)` out of a participant's camera or
/// presentation field, or `None` if absent/paused.
fn extract_video(
    v: &Option<tl::enums::GroupCallParticipantVideo>,
) -> Option<(String, Vec<SsrcGroup>)> {
    let tl::enums::GroupCallParticipantVideo::GroupCallParticipantVideo(v) = v.as_ref()?;
    if v.paused {
        return None;
    }
    Some((v.endpoint.clone(), to_ssrc_groups(&v.source_groups)))
}

fn to_ssrc_groups(groups: &[tl::enums::GroupCallParticipantVideoSourceGroup]) -> Vec<SsrcGroup> {
    groups
        .iter()
        .map(|g| {
            let tl::enums::GroupCallParticipantVideoSourceGroup::GroupCallParticipantVideoSourceGroup(g) = g;
            SsrcGroup {
                semantics: g.semantics.clone(),
                ssrcs: g.sources.iter().map(|&s| s as u32).collect(),
            }
        })
        .collect()
}

// Telegram supergroup IDs come in as -100xxxxxxxxxx; strip the -100 prefix
// to get the raw channel_id that ntgcalls expects.
pub(crate) fn ntg_chat_id(chat_id: i64) -> i64 {
    if chat_id < 0 {
        let abs = -chat_id;
        if abs > 1_000_000_000_000 {
            abs - 1_000_000_000_000
        } else {
            abs
        }
    } else {
        chat_id
    }
}

impl Call {
    pub fn new(client: ferogram::Client, chat_id: i64) -> Self {
        static NTG_LOG_INIT: Once = Once::new();
        NTG_LOG_INIT.call_once(ntgcalls::init_logging);
        let mut ntg = NTgCalls::new();
        let connect_slot: ConnectSlot = Arc::new(Mutex::new(None));

        {
            let connect_slot = connect_slot.clone();
            ntg.on_connection_change(move |_chat_id, info: ConnectionInfo| {
                let mut slot = connect_slot.lock().unwrap();
                match info.state {
                    ConnectionState::Connected => {
                        debug!(target: "tgcalls", "connection established");
                        if let Some(tx) = slot.take() {
                            let _ = tx.send(Ok(()));
                        }
                    }
                    ConnectionState::Failed
                    | ConnectionState::Timeout
                    | ConnectionState::Closed => {
                        warn!(target: "tgcalls", "connection ended: {:?}", info.state);
                        if let Some(tx) = slot.take() {
                            let _ = tx.send(Err(ntgcalls::Error {
                                kind: ntgcalls::ErrorKind::Connection,
                                message: format!("connection ended: {:?}", info.state),
                            }));
                        }
                    }
                    ConnectionState::Connecting => {
                        debug!(target: "tgcalls", "connecting...");
                    }
                }
            });
        }

        Self {
            client,
            chat_id,
            ntg,
            connect_slot,
            state: CallState::Idle,
            active_call: None,
            local_ssrc: None,
            last_left_call: None,
            rejoin_grace_until: None,
            presentation_active: false,
            video_stopped: false,
            video_subs: Arc::new(Mutex::new(HashMap::new())),
            event_handler: None,
        }
    }

    /// Registers a handler for everything in [`CallEvent`] - stream end,
    /// participant changes, unexpected removal, the call ending. Call
    /// before `join()`.
    ///
    /// Must be called from inside a Tokio runtime (it is - every caller
    /// runs from inside `rt.block_on` or `#[tokio::main]`). ntgcalls fires
    /// `on_stream_end` (and every other `on_*` callback) synchronously on
    /// its own native WebRTC thread, never on a Tokio thread, so we can't
    /// just call `handler` in place: if `handler` does anything that needs
    /// a runtime (`tokio::spawn`, `.await`, a timer, ...) it aborts with
    /// "there is no reactor running". We capture this thread's `Handle`
    /// now and `spawn` onto it from the callback instead, so `handler`
    /// always runs as a proper task on the runtime that owns this `Call`.
    pub fn on_event(&mut self, handler: impl Fn(CallEvent) + Send + Sync + 'static) {
        let handler: EventHandler = Arc::new(handler);
        let stream_end_handler = handler.clone();
        let rt_handle = tokio::runtime::Handle::current();
        self.ntg
            .on_stream_end(move |_chat_id, stream_type, device| {
                let stream_end_handler = stream_end_handler.clone();
                let event = CallEvent::StreamEnded(stream_type, device);
                // Hop back onto the Tokio runtime before running user code.
                rt_handle.spawn(async move {
                    stream_end_handler(event);
                });
            });
        self.event_handler = Some(handler);
    }

    fn emit(&self, event: CallEvent) {
        if let Some(handler) = &self.event_handler {
            handler(event);
        }
    }

    pub async fn join(&mut self, media: MediaDescription) -> Result<(), TgCallsError> {
        self.join_inner(media, false).await
    }

    /// Like `join`, but starts a new voice chat first if none is active
    /// yet, instead of failing with `NoActiveGroupCall`.
    pub async fn create_and_join(&mut self, media: MediaDescription) -> Result<(), TgCallsError> {
        self.join_inner(media, true).await
    }

    async fn join_inner(
        &mut self,
        media: MediaDescription,
        auto_start: bool,
    ) -> Result<(), TgCallsError> {
        if self.state != CallState::Idle {
            return Err(TgCallsError::AlreadyJoined);
        }

        let mut attempt = 0;
        loop {
            match self.try_join(media.clone(), auto_start).await {
                Ok(()) => return Ok(()),
                Err(e) if is_transient(&e) && attempt < max_retries_for(&e) => {
                    attempt += 1;
                    let delay = JOIN_RETRY_BASE_DELAY * 2u32.pow(attempt - 1);
                    warn!(
                        "tgcalls: join attempt {} failed ({}), retrying in {:?}",
                        attempt, e, delay
                    );
                    self.state = CallState::Idle;
                    self.active_call = None;
                    self.local_ssrc = None;
                    self.rejoin_grace_until = None;
                    tokio::time::sleep(delay).await;
                }
                Err(e) => {
                    self.state = CallState::Idle;
                    self.local_ssrc = None;
                    self.rejoin_grace_until = None;
                    return Err(e);
                }
            }
        }
    }

    async fn try_join(
        &mut self,
        media: MediaDescription,
        auto_start: bool,
    ) -> Result<(), TgCallsError> {
        self.state = CallState::Joining;

        let (call, created_new) = if auto_start {
            signaling::resolve_or_create_call_with_status(&self.client, self.chat_id).await?
        } else {
            (signaling::resolve_call(&self.client, self.chat_id).await?, false)
        };
        if created_new {
            tokio::time::sleep(NEW_CALL_SETTLE_DELAY).await;
        }
        let ntg_id = ntg_chat_id(self.chat_id);

        // Clear any leftover native connection state if an external event reset
        // this Call back to Idle without stopping ntgcalls.
        let _ = self.ntg.stop(ntg_id).await;

        let params_json = self.ntg.create_call(ntg_id).await?;
        let attempt_ssrc = extract_local_ssrc(&params_json);
        debug!(
            "tgcalls: create params ({} bytes, ssrc={:?}): {}",
            params_json.len(),
            attempt_ssrc,
            params_json
        );

        let mut joined_call: Option<tl::enums::InputGroupCall> = None;
        let mut joined_transport: Option<String> = None;
        let join_res: Result<tl::enums::InputGroupCall, TgCallsError> = async {
            let (tx, rx) = oneshot::channel();
            *self.connect_slot.lock().unwrap() = Some(tx);

            let transport_json = signaling::join_call(
                &self.client,
                call.clone(),
                &params_json,
                media.camera.is_none(),
            )
            .await?;
            joined_transport = Some(transport_json.clone());
            debug!(
                "tgcalls: transport received ({} bytes): {}",
                transport_json.len(),
                transport_json
            );
            joined_call = Some(call.clone());

            self.ntg.connect(ntg_id, &transport_json, false).await?;

            // connect() only dispatches the SDP; Connected arrives via the callback.
            match tokio::time::timeout(Duration::from_secs(20), rx).await {
                Ok(Ok(inner)) => inner?,
                Ok(Err(_)) => {
                    return Err(TgCallsError::TransportParse(
                        "connection callback dropped before completing".into(),
                    ));
                }
                Err(_) => {
                    return Err(TgCallsError::NtgCalls(ntgcalls::Error {
                        kind: ntgcalls::ErrorKind::Connection,
                        message: "connection handshake timed out".into(),
                    }));
                }
            }

            self.ntg
                .set_stream_sources(ntg_id, StreamMode::Capture, &media)
                .await?;

            Ok(call)
        }
        .await;

        match join_res {
            Ok(call) => {
                #[allow(unreachable_patterns)]
                let call_id = match &call {
                    tl::enums::InputGroupCall::InputGroupCall(c) => Some(c.id),
                    _ => None,
                };
                let within_rejoin = matches!(
                    (call_id, self.last_left_call),
                    (Some(cur_id), Some((prev_id, left_at)))
                        if cur_id == prev_id && left_at.elapsed() <= REJOIN_LEFT_MATCH_WINDOW
                );
                self.rejoin_grace_until = within_rejoin
                    .then(|| Instant::now() + REJOIN_STALE_LEFT_GRACE);
                self.last_left_call = None;
                self.local_ssrc = attempt_ssrc;
                self.active_call = Some(call);
                self.state = CallState::Joined;
                self.video_stopped = media.camera.is_none();
                info!(
                    "tgcalls: joined chat {} (ssrc={:?}, rejoin_guard={})",
                    self.chat_id, self.local_ssrc, within_rejoin
                );
                debug!("tgcalls: stream sources configured");
                Ok(())
            }
            Err(err) => {
                let tr_summary = joined_transport
                    .as_deref()
                    .map(summarize_transport)
                    .unwrap_or_else(|| String::from("none"));
                warn!(
                    "tgcalls: join failed for chat {}: {} ({})",
                    self.chat_id, err, tr_summary
                );
                *self.connect_slot.lock().unwrap() = None;
                if let Err(stop_err) = self.ntg.stop(ntg_id).await {
                    debug!("tgcalls: cleanup ntg stop error (ignored): {}", stop_err);
                }
                if let Some(c) = joined_call {
                    if let Err(leave_err) =
                        signaling::leave_call(&self.client, c, attempt_ssrc.unwrap_or(0)).await
                    {
                        debug!("tgcalls: cleanup leave_call error (ignored): {}", leave_err);
                    }
                }
                self.active_call = None;
                self.local_ssrc = None;
                self.rejoin_grace_until = None;
                self.state = CallState::Idle;
                Err(err)
            }
        }
    }

    pub async fn leave(&mut self) -> Result<(), TgCallsError> {
        let call_id = self.group_call_id();
        let source_ssrc = self.local_ssrc.take().unwrap_or(0);
        self.rejoin_grace_until = None;
        if let Some(id) = call_id {
            self.last_left_call = Some((id, Instant::now()));
        }

        if self.state != CallState::Joined {
            *self.connect_slot.lock().unwrap() = None;
            let _ = self.ntg.stop(ntg_chat_id(self.chat_id)).await;
            if let Some(c) = self.active_call.take() {
                let _ = signaling::leave_call(&self.client, c, source_ssrc).await;
            }
            self.video_subs.lock().unwrap().clear();
            self.state = CallState::Idle;
            return Err(TgCallsError::NotJoined);
        }
        self.state = CallState::Leaving;

        if self.presentation_active {
            if let Err(e) = self.stop_presentation().await {
                warn!("tgcalls: stop_presentation error (ignored): {}", e);
            }
        }

        if let Err(e) = self.ntg.stop(ntg_chat_id(self.chat_id)).await {
            warn!("tgcalls: ntg stop error (ignored): {}", e);
        }

        let leave_result = match self.active_call.take() {
            Some(call) => signaling::leave_call(&self.client, call, source_ssrc).await,
            None => Ok(()),
        };

        // Reset unconditionally, even on a signaling failure: the media
        // stream is already stopped above either way, and getting stuck in
        // `Leaving` forever - unable to join() or leave() again - would be
        // strictly worse than surfacing this error while still recovering.
        self.video_subs.lock().unwrap().clear();
        self.state = CallState::Idle;

        if let Err(e) = leave_result {
            warn!(
                "tgcalls: leaveGroupCall signaling failed (state still reset, safe to retry): {}",
                e
            );
            return Err(e);
        }

        info!("tgcalls: left chat {}", self.chat_id);
        Ok(())
    }

    pub async fn join_presentation(
        &mut self,
        screen: VideoDescription,
    ) -> Result<(), TgCallsError> {
        self.require_joined()?;
        if self.presentation_active {
            return Err(TgCallsError::AlreadyJoined);
        }
        let ntg_id = ntg_chat_id(self.chat_id);
        let params_json = self.ntg.init_presentation(ntg_id).await?;
        debug!("tgcalls: presentation params ({} bytes)", params_json.len());

        let call = self
            .active_call
            .as_ref()
            .ok_or(TgCallsError::NotJoined)?
            .clone();
        let transport_json = signaling::join_presentation(&self.client, call, &params_json).await?;
        debug!(
            "tgcalls: presentation transport received ({} bytes)",
            transport_json.len()
        );

        self.ntg.connect(ntg_id, &transport_json, true).await?;

        let desc = MediaDescription {
            microphone: None,
            speaker: None,
            camera: None,
            screen: Some(screen),
        };
        self.ntg
            .set_stream_sources(ntg_id, StreamMode::Capture, &desc)
            .await?;

        self.presentation_active = true;
        info!("tgcalls: presentation started in chat {}", self.chat_id);
        Ok(())
    }

    pub async fn stop_presentation(&mut self) -> Result<(), TgCallsError> {
        self.require_joined()?;
        if !self.presentation_active {
            return Ok(());
        }
        let ntg_id = ntg_chat_id(self.chat_id);
        if let Err(e) = self.ntg.stop_presentation(ntg_id).await {
            warn!("tgcalls: ntg stop_presentation error (ignored): {}", e);
        }
        let call = self
            .active_call
            .as_ref()
            .ok_or(TgCallsError::NotJoined)?
            .clone();
        let leave_result = signaling::leave_presentation(&self.client, call).await;

        // Same reasoning as leave(): the ntg-level stop already happened
        // above, so don't leave presentation_active stuck true on a
        // signaling failure - that would incorrectly block a future
        // join_presentation() until this is retried.
        self.presentation_active = false;

        leave_result?;
        info!("tgcalls: presentation stopped in chat {}", self.chat_id);
        Ok(())
    }

    pub fn is_presentation_active(&self) -> bool {
        self.presentation_active
    }

    /// `user_id` is the participant whose video you want to subscribe to.
    pub async fn add_incoming_video(
        &mut self,
        user_id: i64,
        endpoint: &str,
        ssrc_groups: &[SsrcGroup],
    ) -> Result<u32, TgCallsError> {
        self.require_joined()?;
        Ok(self
            .ntg
            .add_incoming_video(ntg_chat_id(self.chat_id), user_id, endpoint, ssrc_groups)
            .await?)
    }

    pub async fn remove_incoming_video(&mut self, endpoint: &str) -> Result<bool, TgCallsError> {
        self.require_joined()?;
        Ok(self
            .ntg
            .remove_incoming_video(ntg_chat_id(self.chat_id), endpoint)
            .await?)
    }

    pub async fn send_external_frame(
        &mut self,
        device: StreamDevice,
        frame: &[u8],
        frame_data: &FrameData,
    ) -> Result<(), TgCallsError> {
        self.require_joined()?;
        Ok(self
            .ntg
            .send_external_frame(ntg_chat_id(self.chat_id), device, frame, frame_data)
            .await?)
    }

    pub async fn send_broadcast_timestamp(&mut self, timestamp: i64) -> Result<(), TgCallsError> {
        self.require_joined()?;
        Ok(self
            .ntg
            .send_broadcast_timestamp(ntg_chat_id(self.chat_id), timestamp)
            .await?)
    }

    pub async fn send_broadcast_part(
        &mut self,
        segment_id: i64,
        part_id: i32,
        status: MediaSegmentPartStatus,
        quality_update: bool,
        frame: &[u8],
    ) -> Result<(), TgCallsError> {
        self.require_joined()?;
        Ok(self
            .ntg
            .send_broadcast_part(
                ntg_chat_id(self.chat_id),
                segment_id,
                part_id,
                status,
                quality_update,
                Some(frame),
            )
            .await?)
    }

    pub fn is_video_stopped(&self) -> bool {
        self.video_stopped
    }

    /// Registers a callback invoked by `ntgcalls` whenever the call's outgoing
    /// `MediaState` changes (e.g. switching between audio-only and video, pause, mute).
    pub fn on_upgrade(&mut self, handler: impl Fn(ntgcalls::MediaState) + Send + Sync + 'static) {
        let target_ntg_id = ntg_chat_id(self.chat_id);
        self.ntg.on_upgrade(move |ntg_id, state| {
            if ntg_id == target_ntg_id {
                handler(state);
            }
        });
    }

    pub async fn sync_media_state(
        &mut self,
        state: &ntgcalls::MediaState,
    ) -> Result<(), TgCallsError> {
        self.require_joined()?;
        if let Some(call) = self.active_call.clone() {
            signaling::sync_media_state(&self.client, call, state).await?;
            self.video_stopped = state.video_stopped;
        }
        Ok(())
    }

    pub async fn set_stream_sources(
        &mut self,
        stream_mode: StreamMode,
        media: &MediaDescription,
    ) -> Result<(), TgCallsError> {
        self.require_joined()?;
        self.ntg
            .set_stream_sources(ntg_chat_id(self.chat_id), stream_mode, media)
            .await?;
        if stream_mode == StreamMode::Capture {
            if let Some(call) = self.active_call.clone() {
                let want_stopped = media.camera.is_none() && media.screen.is_none();
                if want_stopped != self.video_stopped {
                    match signaling::set_video_stopped(&self.client, call, want_stopped).await {
                        Ok(()) => {
                            self.video_stopped = want_stopped;
                            tracing::info!(
                                "tgcalls: updated Telegram video_stopped={} for chat {}",
                                want_stopped,
                                self.chat_id
                            );
                        }
                        Err(e) => {
                            tracing::warn!(
                                "tgcalls: set_video_stopped({}) failed for chat {}: {}",
                                want_stopped,
                                self.chat_id,
                                e
                            );
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// Starts recording using a [`Media::record_audio`]/[`Media::record_video`]/
    /// [`Media::record_screen`] description. Shorthand for
    /// `set_stream_sources(StreamMode::Playback, media)`.
    pub async fn record(&mut self, media: &MediaDescription) -> Result<(), TgCallsError> {
        self.set_stream_sources(StreamMode::Playback, media).await
    }

    pub async fn cpu_usage(&mut self) -> Result<f64, TgCallsError> {
        Ok(self.ntg.cpu_usage().await?)
    }

    pub async fn call_type(&mut self) -> Result<CallType, TgCallsError> {
        self.require_joined()?;
        Ok(self.ntg.get_call_type(ntg_chat_id(self.chat_id)).await?)
    }

    pub async fn connection_mode(&mut self) -> Result<ConnectionMode, TgCallsError> {
        self.require_joined()?;
        Ok(self
            .ntg
            .get_connection_mode(ntg_chat_id(self.chat_id))
            .await?)
    }

    pub async fn pause(&mut self) -> Result<(), TgCallsError> {
        self.require_joined()?;
        self.ntg.pause(ntg_chat_id(self.chat_id)).await?;
        if let Some(call) = self.active_call.clone() {
            if !self.video_stopped {
                if let Err(e) =
                    signaling::edit_self_participant(&self.client, call, None, None, Some(true), None)
                        .await
                {
                    tracing::warn!(
                        "tgcalls: sync video_paused=true failed for chat {}: {}",
                        self.chat_id,
                        e
                    );
                }
            }
        }
        Ok(())
    }

    pub async fn resume(&mut self) -> Result<(), TgCallsError> {
        self.require_joined()?;
        self.ntg.resume(ntg_chat_id(self.chat_id)).await?;
        if let Some(call) = self.active_call.clone() {
            if !self.video_stopped {
                if let Err(e) = signaling::edit_self_participant(
                    &self.client,
                    call,
                    None,
                    None,
                    Some(false),
                    None,
                )
                .await
                {
                    tracing::warn!(
                        "tgcalls: sync video_paused=false failed for chat {}: {}",
                        self.chat_id,
                        e
                    );
                }
            }
        }
        Ok(())
    }

    /// Seconds of the given stream played so far.
    pub async fn played_seconds(&mut self, stream_mode: StreamMode) -> Result<u64, TgCallsError> {
        self.require_joined()?;
        Ok(self
            .ntg
            .time(ntg_chat_id(self.chat_id), stream_mode)
            .await?)
    }

    pub async fn mute(&mut self) -> Result<(), TgCallsError> {
        self.require_joined()?;
        let call = self
            .active_call
            .as_ref()
            .ok_or(TgCallsError::NotJoined)?
            .clone();
        let _ = self.ntg.mute(ntg_chat_id(self.chat_id)).await;
        signaling::set_muted(&self.client, call, true).await
    }

    pub async fn unmute(&mut self) -> Result<(), TgCallsError> {
        self.require_joined()?;
        let call = self
            .active_call
            .as_ref()
            .ok_or(TgCallsError::NotJoined)?
            .clone();
        let _ = self.ntg.unmute(ntg_chat_id(self.chat_id)).await;
        signaling::set_muted(&self.client, call, false).await
    }

    /// Sets how loud `user_id` sounds to *you* in this call. 0 = muted for
    /// you, 10000 = 100% (default), up to 20000 = 200%. This is a
    /// per-listener preference, not a broadcast-wide control.
    pub async fn set_volume(&self, user_id: i64, volume: i32) -> Result<(), TgCallsError> {
        self.require_joined()?;
        let call = self
            .active_call
            .as_ref()
            .ok_or(TgCallsError::NotJoined)?
            .clone();
        if user_id == 0 {
            return signaling::set_volume(&self.client, call, 0, 0, volume).await;
        }
        let self_id = signaling::get_self_user_id(&self.client).await.ok();
        if self_id == Some(user_id) {
            return signaling::set_volume(&self.client, call, 0, 0, volume).await;
        }
        let access_hash = signaling::get_user_access_hash(&self.client, user_id).await?;
        signaling::set_volume(&self.client, call, user_id, access_hash, volume).await
    }

    /// Fetches every current participant in the group call (paginated
    /// internally).
    pub async fn get_participants(
        &self,
    ) -> Result<Vec<tl::types::GroupCallParticipant>, TgCallsError> {
        self.require_joined()?;
        let call = self
            .active_call
            .as_ref()
            .ok_or(TgCallsError::NotJoined)?
            .clone();
        signaling::get_participants(&self.client, call).await
    }

    /// The voice chat was discarded for everyone - `discarded_id` is the
    /// group call's raw ID from the `GroupCallDiscarded` update. No-op if
    /// it isn't this call's ID.
    pub(crate) async fn handle_call_ended_async(&mut self, discarded_id: i64) {
        if self.group_call_id() != Some(discarded_id) {
            return;
        }
        *self.connect_slot.lock().unwrap() = None;
        let _ = self.ntg.stop(ntg_chat_id(self.chat_id)).await;
        self.video_subs.lock().unwrap().clear();
        self.emit(CallEvent::Ended);
        self.state = CallState::Idle;
        self.active_call = None;
        self.local_ssrc = None;
        self.last_left_call = None;
        self.rejoin_grace_until = None;
    }

    pub fn handle_call_ended(&mut self, discarded_id: i64) {
        if self.group_call_id() != Some(discarded_id) {
            return;
        }
        *self.connect_slot.lock().unwrap() = None;
        self.video_subs.lock().unwrap().clear();
        self.emit(CallEvent::Ended);
        self.state = CallState::Idle;
        self.active_call = None;
        self.local_ssrc = None;
        self.last_left_call = None;
        self.rejoin_grace_until = None;
    }

    /// Auto subscribes/unsubscribes incoming video as participants' camera
    /// or screen-share sources change. [`crate::Calls`] wires this for you;
    /// call it directly only if you're managing `Call` yourself.
    pub async fn handle_participants_update(
        &mut self,
        participants: &[tl::enums::GroupCallParticipant],
    ) -> Result<(), TgCallsError> {
        if self.state != CallState::Joined {
            return Ok(());
        }

        for p in participants {
            let tl::enums::GroupCallParticipant::GroupCallParticipant(p) = p;
            let Some(user_id) = peer_user_id(&p.peer) else {
                continue;
            };

            if p.is_self {
                if !p.left && p.source != 0 && self.local_ssrc.is_none() {
                    self.local_ssrc = Some(p.source);
                }
                if p.left {
                    let decision = decide_self_left(
                        self.local_ssrc,
                        p.source,
                        self.rejoin_grace_until,
                        Instant::now(),
                    );
                    match decision {
                        SelfLeftDecision::IgnoreStaleSsrc => {
                            info!(
                                "tgcalls: ignoring stale self left update for old ssrc={} (active ssrc={:?}) in chat {}",
                                p.source, self.local_ssrc, self.chat_id
                            );
                            continue;
                        }
                        SelfLeftDecision::ConfirmWithServer => {
                            if let Some(call) = self.active_call.clone() {
                                match tokio::time::timeout(
                                    Duration::from_secs(4),
                                    signaling::get_participants(&self.client, call),
                                )
                                .await
                                {
                                    Ok(Ok(list))
                                        if has_active_self_participant(&list, self.local_ssrc) =>
                                    {
                                        info!(
                                            "tgcalls: ignoring transient self left update during rejoin grace (ssrc={}, active={:?}) in chat {}",
                                            p.source, self.local_ssrc, self.chat_id
                                        );
                                        continue;
                                    }
                                    Ok(Ok(_)) => {}
                                    Ok(Err(e)) => {
                                        warn!(
                                            "tgcalls: rejoin self-check failed in chat {} ({}), treating left=true as real",
                                            self.chat_id, e
                                        );
                                    }
                                    Err(_) => {
                                        warn!(
                                            "tgcalls: rejoin self-check timed out in chat {}, treating left=true as real",
                                            self.chat_id
                                        );
                                    }
                                }
                            }
                        }
                        SelfLeftDecision::ProcessLeft => {}
                    }

                    self.emit(CallEvent::ParticipantUpdate {
                        user_id,
                        action: participant_action(p),
                        is_self: true,
                    });
                    *self.connect_slot.lock().unwrap() = None;
                    let _ = self.ntg.stop(ntg_chat_id(self.chat_id)).await;
                    self.video_subs.lock().unwrap().clear();
                    self.emit(CallEvent::Left);
                    self.state = CallState::Idle;
                    self.active_call = None;
                    self.local_ssrc = None;
                    self.rejoin_grace_until = None;
                    return Ok(());
                }
                self.emit(CallEvent::ParticipantUpdate {
                    user_id,
                    action: participant_action(p),
                    is_self: true,
                });
                continue;
            }

            self.emit(CallEvent::ParticipantUpdate {
                user_id,
                action: participant_action(p),
                is_self: false,
            });

            let camera = if p.left {
                None
            } else {
                extract_video(&p.video)
            };
            let presentation = if p.left {
                None
            } else {
                extract_video(&p.presentation)
            };

            self.sync_video_source(user_id, VideoKind::Camera, camera)
                .await;
            self.sync_video_source(user_id, VideoKind::Presentation, presentation)
                .await;
        }
        Ok(())
    }

    /// Adds/removes an incoming video subscription for one participant's
    /// camera or presentation source, only when the endpoint actually
    /// changed. Never holds the tracking lock across an await.
    async fn sync_video_source(
        &mut self,
        user_id: i64,
        kind: VideoKind,
        wanted: Option<(String, Vec<SsrcGroup>)>,
    ) {
        let current = {
            let subs = self.video_subs.lock().unwrap();
            subs.get(&user_id).and_then(|e| match kind {
                VideoKind::Camera => e.camera_endpoint.clone(),
                VideoKind::Presentation => e.presentation_endpoint.clone(),
            })
        };
        let wanted_endpoint = wanted.as_ref().map(|(e, _)| e.clone());
        if current == wanted_endpoint {
            return;
        }

        if let Some(old) = current {
            let _ = self.remove_incoming_video(&old).await;
        }

        match wanted {
            Some((endpoint, groups)) => {
                if self
                    .add_incoming_video(user_id, &endpoint, &groups)
                    .await
                    .is_err()
                {
                    return;
                }
                let mut subs = self.video_subs.lock().unwrap();
                let entry = subs.entry(user_id).or_default();
                match kind {
                    VideoKind::Camera => entry.camera_endpoint = Some(endpoint),
                    VideoKind::Presentation => entry.presentation_endpoint = Some(endpoint),
                }
            }
            None => {
                let mut subs = self.video_subs.lock().unwrap();
                if let Some(entry) = subs.get_mut(&user_id) {
                    match kind {
                        VideoKind::Camera => entry.camera_endpoint = None,
                        VideoKind::Presentation => entry.presentation_endpoint = None,
                    }
                    if entry.camera_endpoint.is_none() && entry.presentation_endpoint.is_none() {
                        subs.remove(&user_id);
                    }
                }
            }
        }
    }

    pub fn state(&self) -> CallState {
        self.state
    }

    /// The active group call's raw ID, used by [`crate::Calls`] to route
    /// `GroupCallParticipants` updates back to the right chat. `None` if
    /// not currently joined.
    pub fn group_call_id(&self) -> Option<i64> {
        match self.active_call.as_ref()? {
            tl::enums::InputGroupCall::InputGroupCall(c) => Some(c.id),
            _ => None,
        }
    }

    pub fn is_joined(&self) -> bool {
        self.state == CallState::Joined
    }

    pub async fn media_state(&mut self) -> Result<ntgcalls::MediaState, TgCallsError> {
        self.require_joined()?;
        Ok(self.ntg.get_state(ntg_chat_id(self.chat_id)).await?)
    }

    fn require_joined(&self) -> Result<(), TgCallsError> {
        if self.state != CallState::Joined {
            return Err(TgCallsError::NotJoined);
        }
        Ok(())
    }
}

impl Drop for Call {
    fn drop(&mut self) {
        if self.state == CallState::Idle {
            return;
        }
        warn!("tgcalls: Call dropped while still joined - stopping stream");

        // Drop can't await; ntg.stop() must run via block_on since NTgCalls
        // isn't Sync and can't cross Handle::spawn's Send bound.
        let ntg = std::mem::take(&mut self.ntg);
        let chat_id = ntg_chat_id(self.chat_id);
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            let handle2 = handle.clone();
            handle.spawn_blocking(move || {
                handle2.block_on(async move {
                    let _ = ntg.stop(chat_id).await;
                });
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transient_classifier_catches_interdc_rpc500_and_timeouts() {
        let interdc = "ferogram error: RPC 500: INTERDC_4_CALL_ERROR".to_uppercase();
        assert!(is_transient_message(&interdc));
        assert_eq!(max_retries_for_message(&interdc), JOIN_MAX_RPC_RETRIES);

        let timeout = "ntgcalls error: Connection: connection ended: Timeout".to_uppercase();
        assert!(is_transient_message(&timeout));
        assert_eq!(max_retries_for_message(&timeout), JOIN_MAX_RETRIES);

        let perm = "CHAT_ADMIN_REQUIRED".to_uppercase();
        assert!(!is_transient_message(&perm));
        assert!(!is_transient(&TgCallsError::NoActiveGroupCall));
    }

    #[tokio::test]
    async fn extract_local_ssrc_from_real_ntg_params() {
        let ntg = NTgCalls::new();
        let params = ntg.create_call(123456).await.expect("create_call");
        assert!(extract_local_ssrc(&params).is_some());
        let _ = ntg.stop(123456).await;

        assert_eq!(extract_local_ssrc(r#"{"ssrc": 636188114}"#), Some(636188114));
        assert_eq!(
            extract_local_ssrc(r#"{"ssrc": 3000000000}"#),
            Some(3_000_000_000u32 as i32)
        );
        assert_eq!(extract_local_ssrc("not-json"), None);
    }

    #[test]
    fn stale_self_left_is_ignored_when_ssrc_differs_or_rejoin_grace_active() {
        let now = Instant::now();
        let grace = Some(now + REJOIN_STALE_LEFT_GRACE);
        let expired = Some(now - Duration::from_secs(1));

        // Exact scenario from live incident: prior audio-only SSRC reports left=true after rejoin
        assert_eq!(
            decide_self_left(Some(636188114), 1872520759, grace, now),
            SelfLeftDecision::IgnoreStaleSsrc
        );
        // Outside grace too, a mismatched non-zero SSRC never belongs to the active session
        assert_eq!(
            decide_self_left(Some(636188114), 1872520759, None, now),
            SelfLeftDecision::IgnoreStaleSsrc
        );

        // Matching SSRC during grace asks server; outside grace processes left
        assert_eq!(
            decide_self_left(Some(636188114), 636188114, grace, now),
            SelfLeftDecision::ConfirmWithServer
        );
        assert_eq!(
            decide_self_left(Some(636188114), 636188114, expired, now),
            SelfLeftDecision::ProcessLeft
        );

        // Source=0 or unknown SSRC inside grace asks server; outside grace processes left
        assert_eq!(
            decide_self_left(None, 0, grace, now),
            SelfLeftDecision::ConfirmWithServer
        );
        assert_eq!(
            decide_self_left(Some(636188114), 0, expired, now),
            SelfLeftDecision::ProcessLeft
        );

        let dummy_peer = |id| {
            tl::enums::Peer::User(tl::types::PeerUser { user_id: id })
        };
        let make_part = |id, is_self, left, source| tl::types::GroupCallParticipant {
            muted: false,
            left,
            can_self_unmute: true,
            just_joined: false,
            versioned: false,
            min: false,
            muted_by_you: false,
            volume_by_admin: false,
            is_self,
            video_joined: true,
            peer: dummy_peer(id),
            date: 0,
            active_date: None,
            source,
            volume: None,
            about: None,
            raise_hand_rating: None,
            video: None,
            presentation: None,
            paid_stars_total: None,
        };
        assert!(has_active_self_participant(
            &[make_part(1, true, false, 636188114)],
            Some(636188114)
        ));
        assert!(!has_active_self_participant(
            &[make_part(1, true, true, 636188114)],
            Some(636188114)
        ));
        assert!(!has_active_self_participant(
            &[make_part(1, true, false, 1872520759)],
            Some(636188114)
        ));
    }
}
