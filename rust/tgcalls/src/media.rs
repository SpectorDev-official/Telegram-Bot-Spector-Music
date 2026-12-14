//! ffmpeg-backed media sources: files, devices, recording, and the
//! probing/aspect-fit logic behind them. No MTProto or ntgcalls-instance
//! state lives here - see `call.rs`/`signaling.rs` for that.

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use ntgcalls::{
    AudioDescription, DeviceInfo, MediaDescription, MediaDevices, MediaSource, NTgCalls,
    VideoDescription,
};

use crate::error::TgCallsError;

/// What one `ffprobe` pass tells us about a source: which stream types are
/// present, and its total duration if it has one. `auto_media`/`auto_media_at`
/// used to need two `has_stream` calls each, plus `Calls::play`/`seek` ran
/// a third probe for duration on top of that - three process spawns for
/// one `play()`. This gets everything in a single call.
#[derive(Debug, Clone, Default)]
pub struct ProbeSummary {
    pub has_video: bool,
    pub has_audio: bool,
    pub duration: Option<Duration>,
    pub video_dims: Option<(u32, u32)>,
    pub text_subtitle_stream_idx: Option<usize>,
}

fn is_text_subtitle_codec(codec_name: &str) -> bool {
    matches!(
        codec_name.to_ascii_lowercase().as_str(),
        "subrip" | "srt" | "ass" | "ssa" | "webvtt" | "mov_text" | "text"
    )
}

fn subtitle_lang_score(lang: &str, title: &str) -> i32 {
    let l = lang.trim().to_ascii_lowercase();
    let t = title.trim().to_ascii_lowercase();
    if matches!(l.as_str(), "per" | "fas" | "fa")
        || t.contains("persian")
        || t.contains("farsi")
        || title.contains("فارسی")
    {
        100
    } else if l.is_empty() || l == "und" {
        70
    } else if matches!(l.as_str(), "ara" | "ar") {
        50
    } else if matches!(l.as_str(), "eng" | "en") {
        40
    } else {
        10
    }
}

fn is_http_url(path: &str) -> bool {
    path.starts_with("http://") || path.starts_with("https://")
}

/// Runs `ffprobe` on `path` and waits on it asynchronously via Tokio's
/// process reactor - no polling loop, no blocking thread. `kill_on_drop`
/// means a timeout actually kills the process instead of leaving it
/// running past our own wait.
pub async fn probe_source(path: &str) -> ProbeSummary {
    let mut cmd = tokio::process::Command::new("ffprobe");
    cmd.args(["-v", "error"]);
    if is_http_url(path) {
        cmd.args(["-rw_timeout", "12000000"]);
    }
    cmd.args([
        "-show_entries",
        "stream=codec_type,codec_name,width,height:stream_disposition=attached_pic:stream_tags=language,title:format=duration",
        "-of",
        "json",
        path,
    ])
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .kill_on_drop(true);

    let Ok(child) = cmd.spawn() else {
        return ProbeSummary::default();
    };

    let Ok(Ok(output)) = tokio::time::timeout(PROBE_TIMEOUT, child.wait_with_output()).await else {
        return ProbeSummary::default();
    };
    if !output.status.success() {
        return ProbeSummary::default();
    }

    parse_probe_json(&output.stdout)
}

fn parse_probe_json(raw: &[u8]) -> ProbeSummary {
    let mut probed = ProbeSummary::default();
    let mut sub_ordinal: usize = 0;
    let mut best_sub: Option<(i32, usize)> = None;

    if let Ok(json) = serde_json::from_slice::<serde_json::Value>(raw) {
        if let Some(streams) = json.get("streams").and_then(|s| s.as_array()) {
            for stream in streams {
                let codec_type = stream
                    .get("codec_type")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let codec_name = stream
                    .get("codec_name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let is_attached_pic = stream
                    .get("disposition")
                    .and_then(|d| d.get("attached_pic"))
                    .and_then(|v| v.as_i64())
                    .unwrap_or(0)
                    == 1;
                match codec_type {
                    "video" if !is_attached_pic => {
                        probed.has_video = true;
                        if probed.video_dims.is_none() {
                            let w = stream.get("width").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
                            let h = stream.get("height").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
                            if w > 0 && h > 0 {
                                probed.video_dims = Some((w, h));
                            }
                        }
                    }
                    "audio" => probed.has_audio = true,
                    "subtitle" => {
                        let ordinal = sub_ordinal;
                        sub_ordinal += 1;
                        if is_text_subtitle_codec(codec_name) {
                            let tags = stream.get("tags");
                            let lang = tags
                                .and_then(|t| t.get("language"))
                                .and_then(|v| v.as_str())
                                .unwrap_or("");
                            let title = tags
                                .and_then(|t| t.get("title"))
                                .and_then(|v| v.as_str())
                                .unwrap_or("");
                            let score = subtitle_lang_score(lang, title);
                            if best_sub.is_none_or(|(b_score, _)| score > b_score) {
                                best_sub = Some((score, ordinal));
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        probed.text_subtitle_stream_idx = best_sub.map(|(_, idx)| idx);
        if let Some(secs) = json
            .get("format")
            .and_then(|f| f.get("duration"))
            .and_then(|d| d.as_str())
            .and_then(|s| s.parse::<f64>().ok())
        {
            if secs.is_finite() && secs > 0.0 {
                probed.duration = Some(Duration::from_secs_f64(secs));
            }
        }
    }
    probed
}

fn fit_probed_dims(
    path: &str,
    probed_dims: Option<(u32, u32)>,
    width: i16,
    height: i16,
) -> (u32, u32) {
    let base_w = (width.max(2) as u32) & !1;
    let base_h = (height.max(2) as u32) & !1;
    match probed_dims {
        Some((ow, oh)) => fit_even(ow, oh, base_w, base_h),
        None => resolve_dims(path, width, height),
    }
}

/// Builds a [`MediaDescription`] for `source`, probing it to pick
/// audio-only vs audio+video. `width`/`height`/`fps` bound the video.
pub async fn auto_media(source: &str, width: i16, height: i16, fps: u8) -> MediaDescription {
    let probed = probe_source(source).await;
    media_for_probe(source, &probed, width, height, fps, Duration::ZERO)
}

/// Like [`auto_media`], starting at `offset` into the source. Used by
/// [`crate::Calls::seek`].
pub async fn auto_media_at(
    source: &str,
    offset: Duration,
    width: i16,
    height: i16,
    fps: u8,
) -> MediaDescription {
    let probed = probe_source(source).await;
    media_for_probe(source, &probed, width, height, fps, offset)
}

/// Like [`auto_media`], but returns the probed duration alongside the
/// media - one `ffprobe` pass covers both instead of two separate calls.
/// What [`crate::Calls::play`] actually uses.
pub async fn auto_media_probed(
    source: &str,
    width: i16,
    height: i16,
    fps: u8,
) -> (MediaDescription, Option<Duration>) {
    let probed = probe_source(source).await;
    (
        media_for_probe(source, &probed, width, height, fps, Duration::ZERO),
        probed.duration,
    )
}

/// Like [`auto_media_at`], but returns the probed duration alongside the
/// media. What [`crate::Calls::seek`] actually uses.
pub async fn auto_media_at_probed(
    source: &str,
    offset: Duration,
    width: i16,
    height: i16,
    fps: u8,
) -> (MediaDescription, Option<Duration>) {
    let probed = probe_source(source).await;
    (
        media_for_probe(source, &probed, width, height, fps, offset),
        probed.duration,
    )
}

pub(crate) fn media_for_probe(
    source: &str,
    probed: &ProbeSummary,
    width: i16,
    height: i16,
    fps: u8,
    offset: Duration,
) -> MediaDescription {
    media_for_probe_mode(source, probed, width, height, fps, offset, false, None)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn media_for_probe_mode(
    source: &str,
    probed: &ProbeSummary,
    width: i16,
    height: i16,
    fps: u8,
    offset: Duration,
    force_audio_only: bool,
    subtitle_burner: Option<&std::path::Path>,
) -> MediaDescription {
    if force_audio_only {
        return if offset.is_zero() {
            Media::audio(source)
        } else {
            Media::audio_at(source, offset)
        };
    }
    let sub_cmd_override = probed
        .text_subtitle_stream_idx
        .zip(subtitle_burner)
        .map(|(sub_idx, burner)| {
            let (w, h) = fit_probed_dims(source, probed.video_dims, width, height);
            (
                w,
                h,
                sub_video_cmd(burner, source, w, h, fps, offset, sub_idx),
            )
        });
    match (probed.has_video, probed.has_audio) {
        (true, true) => {
            if let Some((w, h, input)) = sub_cmd_override {
                Media::av_custom_video(source, input, w, h, fps, offset)
            } else {
                let (w, h) = fit_probed_dims(source, probed.video_dims, width, height);
                Media::av_raw_dims(source, source, w, h, fps, offset)
            }
        }
        (true, false) => {
            if let Some((w, h, input)) = sub_cmd_override {
                Media::video_custom_input(input, w, h, fps)
            } else {
                let (w, h) = fit_probed_dims(source, probed.video_dims, width, height);
                Media::video_raw_dims(source, w, h, fps, offset)
            }
        }
        _ if offset.is_zero() => Media::audio(source),
        _ => Media::audio_at(source, offset),
    }
}

fn sub_video_cmd(
    burner: &std::path::Path,
    path: &str,
    w: u32,
    h: u32,
    fps: u8,
    offset: Duration,
    sub_idx: usize,
) -> String {
    let burner_q = shell_quote(&burner.to_string_lossy());
    let path_q = shell_quote(path);
    let offset_ms = offset.as_millis();
    // ntgcalls ShellReader passes argv[0] to boost::process find_executable, which rejects
    // leading slashes (absolute paths). Wrapping in bare `sh -c 'exec ...'` keeps `$PATH`
    // lookup working while running the exact binary without an extra shell process.
    let inner = format!(
        "exec {burner_q} --sub-video-pipe --url {path_q} --w {w} --h {h} --fps {fps} --offset-ms {offset_ms} --sub-idx {sub_idx}"
    );
    format!("sh -c {}", shell_quote(&inner))
}

pub struct Media;

/// How long we wait on `ffprobe` before giving up and falling back to the
/// caller-requested dimensions as-is.
const PROBE_TIMEOUT: Duration = Duration::from_secs(15);

const RECONNECT_FLAGS: &str =
    "-rw_timeout 15000000 -reconnect 1 -reconnect_streamed 1 -reconnect_on_network_error 1 -reconnect_delay_max 2";

/// A URL or remote stream needs `-reconnect*` flags, a local file doesn't.
fn needs_reconnect(path: &str) -> bool {
    is_http_url(path)
}

/// Runs `child` to completion, killing it if it overruns `timeout`.
fn run_with_timeout(
    mut child: std::process::Child,
    timeout: Duration,
) -> Option<std::process::Output> {
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {
                if start.elapsed() > timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    return None;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(_) => return None,
        }
    }
    child.wait_with_output().ok()
}

/// Total duration of `path`, or `None` if ffprobe fails/times out or the
/// source has no fixed length (a live stream, a device).
pub async fn probe_duration(path: &str) -> Option<Duration> {
    probe_source(path).await.duration
}

/// Reads the source's real width/height via ffprobe. Returns `None` if
/// ffprobe is missing, times out, or the source has no video stream.
fn probe_dimensions(path: &str) -> Option<(u32, u32)> {
    let child = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=width,height",
            "-of",
            "csv=s=x:p=0",
            path,
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()?;

    let output = run_with_timeout(child, PROBE_TIMEOUT)?;
    if !output.status.success() {
        return None;
    }

    let text = String::from_utf8_lossy(&output.stdout);
    let line = text.lines().find(|l| l.contains('x'))?;
    let mut parts = line.trim().split('x');
    let w: u32 = parts.next()?.parse().ok()?;
    let h: u32 = parts.next()?.parse().ok()?;
    (w > 0 && h > 0).then_some((w, h))
}

/// Fits `orig` into the `target` box preserving aspect ratio, then rounds
/// both dimensions down to even (yuv420p requires even width/height).
fn fit_even(orig_w: u32, orig_h: u32, target_w: u32, target_h: u32) -> (u32, u32) {
    let ratio = orig_w as f64 / orig_h as f64;
    let mut new_w = target_w.min(orig_w).max(2);
    let mut new_h = (new_w as f64 / ratio).round() as u32;
    if new_h > target_h {
        new_h = target_h.max(2);
        new_w = (new_h as f64 * ratio).round() as u32;
    }
    if !new_w.is_multiple_of(2) {
        new_w -= 1;
    }
    if !new_h.is_multiple_of(2) {
        new_h -= 1;
    }
    (new_w.max(2), new_h.max(2))
}

/// Fits `width`x`height` to the source's real aspect ratio via ffprobe,
/// falling back to the raw (rounded-even) box if probing fails.
fn resolve_dims(path: &str, width: i16, height: i16) -> (u32, u32) {
    let base_w = (width.max(2) as u32) & !1;
    let base_h = (height.max(2) as u32) & !1;
    match probe_dimensions(path) {
        Some((ow, oh)) => fit_even(ow, oh, base_w, base_h),
        None => (base_w, base_h),
    }
}

/// Quotes `s` for safe interpolation into the shell command string
/// `MediaSource::Shell` runs. ntgcalls executes this through a real shell
/// (`boost::process::shell`, `/bin/sh -c` on POSIX) - Rust's `{:?}` debug
/// formatting only escapes `"`/`\`/control characters, not shell
/// metacharacters, so a path containing `$(...)` or backticks would still
/// run as a subcommand. Single-quoting closes that off: nothing is special
/// inside `'...'` except `'` itself, which gets closed, escaped, and
/// reopened.
fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

fn audio_cmd(path: &str, offset: Duration) -> String {
    let reconnect = if needs_reconnect(path) {
        RECONNECT_FLAGS
    } else {
        ""
    };
    let seek = seek_flag(offset);
    let path = shell_quote(path);
    format!(
        "ffmpeg -v error -threads 1 -probesize 5M -analyzeduration 5M \
         {seek}{reconnect} -i {path} -vn -f s16le -ar 48000 -ac 2 pipe:1"
    )
}

fn video_cmd(path: &str, w: u32, h: u32, fps: u8, offset: Duration) -> String {
    let reconnect = if needs_reconnect(path) {
        RECONNECT_FLAGS
    } else {
        ""
    };
    let seek = seek_flag(offset);
    let path = shell_quote(path);
    format!(
        "ffmpeg -v error -threads 2 -probesize 5M -analyzeduration 5M \
         {seek}{reconnect} -i {path} -an -f rawvideo -pix_fmt yuv420p \
         -vf scale={w}:{h}:flags=fast_bilinear,fps={fps} pipe:1"
    )
}

/// `-ss` before `-i` is fast, keyframe-based input seeking (as opposed to
/// `-ss` after `-i`, which decodes from the start - slow). Empty for zero
/// offset so the command looks identical to the no-seek case.
fn seek_flag(offset: Duration) -> String {
    if offset.is_zero() {
        String::new()
    } else {
        format!("-ss {:.3} ", offset.as_secs_f64())
    }
}

fn record_audio_cmd(path: &str) -> String {
    format!(
        "ffmpeg -v error -f s16le -ar 48000 -ac 2 -i pipe:0 -y {}",
        shell_quote(path)
    )
}

fn record_video_cmd(path: &str, w: u32, h: u32, fps: u8) -> String {
    format!(
        "ffmpeg -v error -f rawvideo -pix_fmt yuv420p -s {w}x{h} -r {fps} -i pipe:0 -y {}",
        shell_quote(path)
    )
}

impl Media {
    /// Audio from any format ffmpeg understands, decoded to s16le 48kHz stereo PCM.
    pub fn audio(path: impl Into<String>) -> MediaDescription {
        let path = path.into();
        MediaDescription {
            microphone: Some(AudioDescription {
                media_source: MediaSource::Shell,
                sample_rate: 48000,
                channel_count: 2,
                input: audio_cmd(&path, Duration::ZERO),
                keep_open: false,
            }),
            speaker: None,
            camera: None,
            screen: None,
        }
    }

    /// Like [`Media::audio`], starting playback at `offset` into the source
    /// (fast, keyframe-based - see the module docs on seeking for the
    /// accuracy tradeoff).
    pub fn audio_at(path: impl Into<String>, offset: Duration) -> MediaDescription {
        let path = path.into();
        MediaDescription {
            microphone: Some(AudioDescription {
                media_source: MediaSource::Shell,
                sample_rate: 48000,
                channel_count: 2,
                input: audio_cmd(&path, offset),
                keep_open: false,
            }),
            speaker: None,
            camera: None,
            screen: None,
        }
    }

    /// Audio from a raw s16le PCM file (48kHz stereo). Skips ffmpeg entirely.
    pub fn audio_raw(path: impl Into<String>) -> MediaDescription {
        MediaDescription {
            microphone: Some(AudioDescription {
                media_source: MediaSource::File,
                sample_rate: 48000,
                channel_count: 2,
                input: path.into(),
                keep_open: false,
            }),
            speaker: None,
            camera: None,
            screen: None,
        }
    }

    /// Video from any format ffmpeg understands, decoded to raw YUV420p.
    /// `width`/`height` is a bounding box - the source is fit into it
    /// preserving real aspect ratio, never stretched.
    pub fn video(path: impl Into<String>, width: i16, height: i16, fps: u8) -> MediaDescription {
        let path = path.into();
        let (w, h) = resolve_dims(&path, width, height);
        MediaDescription {
            microphone: None,
            speaker: None,
            camera: Some(VideoDescription {
                media_source: MediaSource::Shell,
                width: w as i16,
                height: h as i16,
                fps,
                input: video_cmd(&path, w, h, fps, Duration::ZERO),
                keep_open: false,
            }),
            screen: None,
        }
    }

    /// Like [`Media::video`], starting at `offset` into the source.
    pub fn video_at(
        path: impl Into<String>,
        offset: Duration,
        width: i16,
        height: i16,
        fps: u8,
    ) -> MediaDescription {
        let path = path.into();
        let (w, h) = resolve_dims(&path, width, height);
        MediaDescription {
            microphone: None,
            speaker: None,
            camera: Some(VideoDescription {
                media_source: MediaSource::Shell,
                width: w as i16,
                height: h as i16,
                fps,
                input: video_cmd(&path, w, h, fps, offset),
                keep_open: false,
            }),
            screen: None,
        }
    }

    /// Audio + video from file(s) via ffmpeg. `audio_path` and `video_path`
    /// can be the same file - two separate ffmpeg processes are spawned.
    pub fn av(
        audio_path: impl Into<String>,
        video_path: impl Into<String>,
        width: i16,
        height: i16,
        fps: u8,
    ) -> MediaDescription {
        let audio_path = audio_path.into();
        let video_path = video_path.into();
        let (w, h) = resolve_dims(&video_path, width, height);
        MediaDescription {
            microphone: Some(AudioDescription {
                media_source: MediaSource::Shell,
                sample_rate: 48000,
                channel_count: 2,
                input: audio_cmd(&audio_path, Duration::ZERO),
                keep_open: false,
            }),
            speaker: None,
            camera: Some(VideoDescription {
                media_source: MediaSource::Shell,
                width: w as i16,
                height: h as i16,
                fps,
                input: video_cmd(&video_path, w, h, fps, Duration::ZERO),
                keep_open: false,
            }),
            screen: None,
        }
    }

    /// Like [`Media::av`], starting both streams at `offset` into the source.
    pub fn av_at(
        audio_path: impl Into<String>,
        video_path: impl Into<String>,
        offset: Duration,
        width: i16,
        height: i16,
        fps: u8,
    ) -> MediaDescription {
        let audio_path = audio_path.into();
        let video_path = video_path.into();
        let (w, h) = resolve_dims(&video_path, width, height);
        Self::av_raw_dims(&audio_path, &video_path, w, h, fps, offset)
    }

    fn video_custom_input(input: String, w: u32, h: u32, fps: u8) -> MediaDescription {
        MediaDescription {
            microphone: None,
            speaker: None,
            camera: Some(VideoDescription {
                media_source: MediaSource::Shell,
                width: w as i16,
                height: h as i16,
                fps,
                input,
                keep_open: false,
            }),
            screen: None,
        }
    }

    fn av_custom_video(
        audio_path: &str,
        video_input: String,
        w: u32,
        h: u32,
        fps: u8,
        offset: Duration,
    ) -> MediaDescription {
        MediaDescription {
            microphone: Some(AudioDescription {
                media_source: MediaSource::Shell,
                sample_rate: 48000,
                channel_count: 2,
                input: audio_cmd(audio_path, offset),
                keep_open: false,
            }),
            speaker: None,
            camera: Some(VideoDescription {
                media_source: MediaSource::Shell,
                width: w as i16,
                height: h as i16,
                fps,
                input: video_input,
                keep_open: false,
            }),
            screen: None,
        }
    }

    fn video_raw_dims(
        path: &str,
        w: u32,
        h: u32,
        fps: u8,
        offset: Duration,
    ) -> MediaDescription {
        MediaDescription {
            microphone: None,
            speaker: None,
            camera: Some(VideoDescription {
                media_source: MediaSource::Shell,
                width: w as i16,
                height: h as i16,
                fps,
                input: video_cmd(path, w, h, fps, offset),
                keep_open: false,
            }),
            screen: None,
        }
    }

    fn av_raw_dims(
        audio_path: &str,
        video_path: &str,
        w: u32,
        h: u32,
        fps: u8,
        offset: Duration,
    ) -> MediaDescription {
        MediaDescription {
            microphone: Some(AudioDescription {
                media_source: MediaSource::Shell,
                sample_rate: 48000,
                channel_count: 2,
                input: audio_cmd(audio_path, offset),
                keep_open: false,
            }),
            speaker: None,
            camera: Some(VideoDescription {
                media_source: MediaSource::Shell,
                width: w as i16,
                height: h as i16,
                fps,
                input: video_cmd(video_path, w, h, fps, offset),
                keep_open: false,
            }),
            screen: None,
        }
    }

    /// Screen-share presentation source.
    pub fn screen(width: i16, height: i16, fps: u8) -> VideoDescription {
        VideoDescription {
            media_source: MediaSource::Desktop,
            width,
            height,
            fps,
            input: String::new(),
            keep_open: false,
        }
    }

    /// Video source fed entirely via `Call::send_external_frame`.
    pub fn external_video(width: i16, height: i16, fps: u8) -> VideoDescription {
        VideoDescription {
            media_source: MediaSource::External,
            width,
            height,
            fps,
            input: String::new(),
            keep_open: true,
        }
    }

    /// Audio source fed entirely via `Call::send_external_frame`.
    pub fn external_audio(sample_rate: u32, channels: u8) -> AudioDescription {
        AudioDescription {
            media_source: MediaSource::External,
            sample_rate,
            channel_count: channels,
            input: String::new(),
            keep_open: true,
        }
    }

    /// Lists the physical mic/speaker/camera/screen devices ntgcalls can see
    /// on this machine.
    pub fn list_devices() -> Result<MediaDevices, TgCallsError> {
        Ok(NTgCalls::get_media_devices()?)
    }

    /// A physical microphone as the outgoing audio source.
    pub fn microphone(device: &DeviceInfo) -> AudioDescription {
        AudioDescription {
            media_source: MediaSource::Device,
            sample_rate: 48000,
            channel_count: 2,
            input: device.metadata.clone(),
            keep_open: true,
        }
    }

    /// A physical camera as the outgoing video source.
    pub fn camera(device: &DeviceInfo, width: i16, height: i16, fps: u8) -> VideoDescription {
        VideoDescription {
            media_source: MediaSource::Device,
            width,
            height,
            fps,
            input: device.metadata.clone(),
            keep_open: true,
        }
    }

    /// A physical speaker as the destination for the call's incoming audio
    /// (as opposed to recording it to a file - see [`Media::record_audio`]).
    /// Put the result in `MediaDescription.microphone` and pass
    /// `StreamMode::Playback` - the same field used for capture is reused
    /// for the receive direction, same as recording; there's no separate
    /// slot for it.
    pub fn speaker(device: &DeviceInfo) -> AudioDescription {
        AudioDescription {
            media_source: MediaSource::Device,
            sample_rate: 48000,
            channel_count: 2,
            input: device.metadata.clone(),
            keep_open: true,
        }
    }

    /// Records the call's incoming audio to `path` (encoded by ffmpeg from
    /// raw PCM). Pass to `Call::set_stream_sources`/`Call::record` with
    /// `StreamMode::Playback`, not `Capture` - same field, opposite
    /// direction, controlled entirely by the mode you pass.
    pub fn record_audio(path: impl Into<String>) -> MediaDescription {
        let path = path.into();
        MediaDescription {
            microphone: Some(AudioDescription {
                media_source: MediaSource::Shell,
                sample_rate: 48000,
                channel_count: 2,
                input: record_audio_cmd(&path),
                keep_open: false,
            }),
            speaker: None,
            camera: None,
            screen: None,
        }
    }

    /// Records the call's incoming camera video to `path`. Use
    /// [`Media::record_screen`] for an incoming screen-share instead. Same
    /// `StreamMode::Playback` caveat as [`Media::record_audio`].
    pub fn record_video(
        path: impl Into<String>,
        width: i16,
        height: i16,
        fps: u8,
    ) -> MediaDescription {
        let path = path.into();
        let w = (width.max(2) as u32) & !1;
        let h = (height.max(2) as u32) & !1;
        MediaDescription {
            microphone: None,
            speaker: None,
            camera: Some(VideoDescription {
                media_source: MediaSource::Shell,
                width: w as i16,
                height: h as i16,
                fps,
                input: record_video_cmd(&path, w, h, fps),
                keep_open: false,
            }),
            screen: None,
        }
    }

    /// Records an incoming screen-share to `path`, as opposed to camera
    /// video - see [`Media::record_video`].
    pub fn record_screen(
        path: impl Into<String>,
        width: i16,
        height: i16,
        fps: u8,
    ) -> MediaDescription {
        let path = path.into();
        let w = (width.max(2) as u32) & !1;
        let h = (height.max(2) as u32) & !1;
        MediaDescription {
            microphone: None,
            speaker: None,
            camera: None,
            screen: Some(VideoDescription {
                media_source: MediaSource::Shell,
                width: w as i16,
                height: h as i16,
                fps,
                input: record_video_cmd(&path, w, h, fps),
                keep_open: false,
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn optimized_ffmpeg_commands_cap_threads_and_use_fast_bilinear() {
        let v = video_cmd("https://cdn.example.com/movie.mp4", 854, 480, 24, Duration::from_secs(12));
        assert!(v.contains("-threads 2"));
        assert!(v.contains("-probesize 5M -analyzeduration 5M"));
        assert!(v.contains("-ss 12.000"));
        assert!(v.contains("scale=854:480:flags=fast_bilinear,fps=24"));

        let a = audio_cmd("/tmp/song.mp3", Duration::ZERO);
        assert!(a.contains("-threads 1"));
        assert!(a.contains("-vn -f s16le -ar 48000 -ac 2 pipe:1"));
    }

    #[test]
    fn media_for_probe_mode_respects_audio_only_override() {
        let probed = ProbeSummary {
            has_audio: true,
            has_video: true,
            duration: Some(Duration::from_secs(3600)),
            video_dims: Some((1920, 1080)),
            text_subtitle_stream_idx: Some(1),
        };

        let av = media_for_probe_mode(
            "https://cdn.example.com/film.mp4",
            &probed,
            854,
            480,
            24,
            Duration::ZERO,
            false,
            None,
        );
        assert!(av.microphone.is_some());
        let cam = av.camera.expect("video mode includes camera");
        assert_eq!((cam.width, cam.height, cam.fps), (854, 480, 24));

        let burner = std::path::Path::new("/usr/local/bin/music-player-bot");
        let av_sub = media_for_probe_mode(
            "http://127.0.0.1:8000/s/abc/media.mkv",
            &probed,
            854,
            480,
            24,
            Duration::from_secs(30),
            false,
            Some(burner),
        );
        let cam_sub = av_sub.camera.expect("subtitle burner mode includes camera");
        assert!(cam_sub.input.contains("--sub-video-pipe"));
        assert!(cam_sub.input.contains("--sub-idx 1"));
        assert!(cam_sub.input.contains("--offset-ms 30000"));

        let audio_only = media_for_probe_mode(
            "https://cdn.example.com/film.mp4",
            &probed,
            854,
            480,
            24,
            Duration::from_secs(45),
            true,
            Some(burner),
        );
        assert!(audio_only.microphone.is_some());
        assert!(audio_only.camera.is_none());
    }

    #[test]
    fn parse_probe_json_selects_persian_text_subtitle_ordinal() {
        let sample = br#"{
            "streams": [
                {"codec_type": "video", "codec_name": "h264", "width": 1280, "height": 720, "disposition": {"attached_pic": 0}},
                {"codec_type": "audio", "codec_name": "aac"},
                {"codec_type": "subtitle", "codec_name": "hdmv_pgs_subtitle", "tags": {"language": "per"}},
                {"codec_type": "subtitle", "codec_name": "subrip", "tags": {"language": "eng"}},
                {"codec_type": "subtitle", "codec_name": "ass", "tags": {"language": "per", "title": "Persian"}}
            ],
            "format": {"duration": "5400.5"}
        }"#;
        let probed = parse_probe_json(sample);
        assert!(probed.has_video);
        assert!(probed.has_audio);
        assert_eq!(probed.video_dims, Some((1280, 720)));
        assert_eq!(probed.text_subtitle_stream_idx, Some(2));
        assert_eq!(probed.duration, Some(Duration::from_secs_f64(5400.5)));
    }

    #[tokio::test]
    async fn sub_video_cmd_passes_ntgcalls_shell_reader_lookup() {
        let cmd = sub_video_cmd(
            std::path::Path::new("/bin/true"),
            "/tmp/sample movie.mkv",
            1280,
            720,
            24,
            Duration::from_millis(1500),
            2,
        );
        assert!(cmd.starts_with("sh -c "), "expected bare sh wrapper: {cmd}");
        assert!(cmd.contains("/bin/true"));
        assert!(cmd.contains("--sub-video-pipe"));

        let ntg = ntgcalls::NTgCalls::new();
        let _ = ntg.create_call(999112).await;
        let desc = MediaDescription {
            microphone: Some(AudioDescription {
                media_source: MediaSource::Shell,
                sample_rate: 48000,
                channel_count: 2,
                input: cmd,
                keep_open: false,
            }),
            speaker: None,
            camera: None,
            screen: None,
        };
        let res = ntg
            .set_stream_sources(999112, ntgcalls::StreamMode::Capture, &desc)
            .await;
        let _ = ntg.stop(999112).await;
        assert!(
            res.is_ok(),
            "ntgcalls ShellReader rejected generated sub_video_cmd: {res:?}"
        );
    }
}
