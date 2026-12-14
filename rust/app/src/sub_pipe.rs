use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Result, anyhow};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

const VAZIRMATN_BOLD: &str = "/usr/share/fonts/truetype/vazirmatn/Vazirmatn-Bold.ttf";
const MAX_CUES_BUFFER: usize = 512;
const MAX_RENDER_CACHE: usize = 24;

fn resolve_vazirmatn_font_from_roots(
    custom_env: Option<&str>,
    exe_path: Option<&Path>,
    bot_root: Option<&str>,
    system_path: &Path,
) -> Option<PathBuf> {
    if let Some(p) = custom_env.map(str::trim).filter(|s| !s.is_empty()) {
        let candidate = PathBuf::from(p);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    if let Some(exe) = exe_path {
        for ancestor in exe.ancestors().skip(1).take(5) {
            let candidate = ancestor.join("assets/fonts/Vazirmatn-Bold.ttf");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    if let Some(root) = bot_root.map(str::trim).filter(|s| !s.is_empty()) {
        let candidate = PathBuf::from(root).join("assets/fonts/Vazirmatn-Bold.ttf");
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    if system_path.is_file() {
        return Some(system_path.to_path_buf());
    }
    None
}

fn resolve_vazirmatn_font_path() -> Option<PathBuf> {
    let custom = std::env::var("SUB_FONT_PATH").ok();
    let exe = std::env::current_exe().ok();
    let root = std::env::var("BOT_ROOT_DIR").ok();
    resolve_vazirmatn_font_from_roots(
        custom.as_deref(),
        exe.as_deref(),
        root.as_deref(),
        Path::new(VAZIRMATN_BOLD),
    )
}

#[derive(Debug, Clone)]
pub struct SrtCue {
    pub start_ms: u64,
    pub end_ms: u64,
    pub text: String,
}

struct RenderedStrip {
    w: usize,
    h: usize,
    y_plane: Vec<u8>,
    u_plane: Vec<u8>,
    v_plane: Vec<u8>,
    a_y: Vec<u8>,
    a_uv: Vec<u8>,
    min_y: usize,
    max_y: usize,
}

struct SubPipeArgs {
    url: String,
    w: usize,
    h: usize,
    fps: u32,
    offset_ms: u64,
    sub_idx: usize,
}

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub fn should_run_sub_video_pipe(args: &[String]) -> bool {
    args.iter().any(|a| a == "--sub-video-pipe")
}

fn parse_args(args: &[String]) -> Result<SubPipeArgs> {
    let get_val = |flag: &str| -> Option<String> {
        args.windows(2)
            .find(|w| w[0] == flag)
            .map(|w| w[1].clone())
    };
    let url = get_val("--url").ok_or_else(|| anyhow!("missing --url"))?;
    let w: usize = get_val("--w")
        .and_then(|s| s.parse().ok())
        .unwrap_or(854)
        .max(2)
        & !1;
    let h: usize = get_val("--h")
        .and_then(|s| s.parse().ok())
        .unwrap_or(480)
        .max(2)
        & !1;
    let fps: u32 = get_val("--fps")
        .and_then(|s| s.parse().ok())
        .unwrap_or(24)
        .clamp(1, 60);
    let offset_ms: u64 = get_val("--offset-ms")
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let sub_idx: usize = get_val("--sub-idx")
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    Ok(SubPipeArgs {
        url,
        w,
        h,
        fps,
        offset_ms,
        sub_idx,
    })
}

pub async fn run_sub_video_pipe(args: &[String]) -> Result<()> {
    let cfg = parse_args(args)?;
    let strip_h = (((cfg.h as f32) * 0.24).round() as usize).clamp(88, cfg.h) & !1;
    let y_offset = cfg.h - strip_h;

    let tmp_dir = std::env::temp_dir().join(format!(
        "sp_sub_{}_{}",
        std::process::id(),
        &uuid::Uuid::new_v4().simple().to_string()[..8]
    ));
    tokio::fs::create_dir_all(&tmp_dir).await?;
    let _dir_guard = TempDirGuard(tmp_dir.clone());
    let fifo_path = tmp_dir.join("sub.srt");

    let mkfifo_status = Command::new("mkfifo").arg(&fifo_path).status().await?;
    if !mkfifo_status.success() {
        return Err(anyhow!("mkfifo failed"));
    }

    let cues: Arc<Mutex<VecDeque<SrtCue>>> = Arc::new(Mutex::new(VecDeque::new()));
    let render_cache: Arc<tokio::sync::Mutex<HashMap<String, Arc<RenderedStrip>>>> =
        Arc::new(tokio::sync::Mutex::new(HashMap::new()));
    let inflight_renders: Arc<tokio::sync::Mutex<std::collections::HashSet<String>>> =
        Arc::new(tokio::sync::Mutex::new(std::collections::HashSet::new()));

    // Open FIFO reader task BEFORE spawning ffmpeg so pipe opens cleanly without blocking.
    let cues_reader = cues.clone();
    let fifo_clone = fifo_path.clone();
    let tmp_for_render = tmp_dir.clone();
    let cache_reader = render_cache.clone();
    let inflight_reader = inflight_renders.clone();
    let w_val = cfg.w;
    let sub_task = tokio::spawn(async move {
        let Ok(mut f) = tokio::net::unix::pipe::OpenOptions::new().open_receiver(&fifo_clone) else {
            return;
        };
        let mut raw_acc = String::new();
        let mut buf = [0u8; 4096];
        loop {
            match f.read(&mut buf).await {
                Ok(0) | Err(_) => {
                    if !raw_acc.trim().is_empty() {
                        raw_acc.push_str("\n\n");
                    } else {
                        break;
                    }
                }
                Ok(n) => {
                    raw_acc.push_str(&String::from_utf8_lossy(&buf[..n]));
                }
            }
            let normalized = raw_acc.replace("\r\n", "\n").replace('\r', "\n");
            let ends_clean = normalized.ends_with("\n\n");
            let mut blocks: Vec<&str> = normalized.split("\n\n").collect();
            let leftover = if ends_clean {
                String::new()
            } else {
                blocks.pop().unwrap_or("").to_string()
            };

            let mut newly_parsed = Vec::new();
            for blk in blocks {
                if let Some(cue) = parse_srt_block(blk) {
                    newly_parsed.push(cue);
                }
            }
            raw_acc = leftover;

            if !newly_parsed.is_empty() {
                let to_prewarm: Vec<String> = newly_parsed.iter().map(|c| c.text.clone()).collect();
                {
                    let mut q = cues_reader.lock().unwrap();
                    for c in newly_parsed {
                        q.push_back(c);
                    }
                    while q.len() > MAX_CUES_BUFFER {
                        q.pop_front();
                    }
                }
                for txt in to_prewarm {
                    let already = cache_reader.lock().await.contains_key(&txt)
                        || !inflight_reader.lock().await.insert(txt.clone());
                    if already {
                        continue;
                    }
                    let td = tmp_for_render.clone();
                    let cr = cache_reader.clone();
                    let inf = inflight_reader.clone();
                    tokio::spawn(async move {
                        if let Some(strip) = render_cue_strip(&td, w_val, strip_h, &txt).await {
                            let mut c = cr.lock().await;
                            if c.len() >= MAX_RENDER_CACHE
                                && let Some(old_k) = c.keys().next().cloned()
                            {
                                c.remove(&old_k);
                            }
                            c.insert(txt.clone(), Arc::new(strip));
                        }
                        inf.lock().await.remove(&txt);
                    });
                }
            }
        }
    });

    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-v", "error", "-y", "-threads", "2", "-probesize", "5M", "-analyzeduration", "5M"]);
    let off_str = if cfg.offset_ms > 0 {
        Some(format!("{:.3}", cfg.offset_ms as f64 / 1000.0))
    } else {
        None
    };
    if let Some(ref ss) = off_str {
        cmd.args(["-ss", ss, "-copyts"]);
    }
    if cfg.url.starts_with("http://") || cfg.url.starts_with("https://") {
        cmd.args([
            "-rw_timeout",
            "15000000",
            "-reconnect",
            "1",
            "-reconnect_streamed",
            "1",
            "-reconnect_on_network_error",
            "1",
            "-reconnect_delay_max",
            "2",
        ]);
    }
    cmd.args(["-i", &cfg.url]);

    if let Some(ref ss) = off_str {
        cmd.args(["-ss", ss]);
    }
    let vf = format!("scale={}:{}:flags=fast_bilinear,fps={}", cfg.w, cfg.h, cfg.fps);
    cmd.args([
        "-map",
        "0:v:0",
        "-an",
        "-sn",
        "-f",
        "rawvideo",
        "-pix_fmt",
        "yuv420p",
        "-vf",
        &vf,
        "pipe:1",
    ]);

    let sub_map = format!("0:s:{}", cfg.sub_idx);
    cmd.args([
        "-vn",
        "-an",
        "-map",
        &sub_map,
        "-f",
        "srt",
        "-flush_packets",
        "1",
    ])
    .arg(&fifo_path);

    cmd.stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let mut child = cmd.spawn()?;
    if let Some(mut err_pipe) = child.stderr.take() {
        tokio::spawn(async move {
            let mut buf = Vec::new();
            let _ = err_pipe.read_to_end(&mut buf).await;
            if !buf.is_empty() {
                let _ = tokio::io::stderr().write_all(&buf).await;
            }
        });
    }
    let mut child_stdout = child
        .stdout
        .take()
        .ok_or_else(|| anyhow!("missing ffmpeg stdout"))?;

    let frame_size = cfg.w * cfg.h * 3 / 2;
    let mut frame_buf = vec![0u8; frame_size];
    let mut out = tokio::io::stdout();
    let mut frame_idx: u64 = 0;

    loop {
        if let Err(e) = child_stdout.read_exact(&mut frame_buf).await {
            if e.kind() != std::io::ErrorKind::UnexpectedEof {
                break;
            }
            break;
        }
        let pts_ms = cfg.offset_ms + (frame_idx * 1000) / u64::from(cfg.fps);
        frame_idx += 1;

        let active_text = {
            let mut q = cues.lock().unwrap();
            while let Some(front) = q.front() {
                if front.end_ms + 3000 < pts_ms {
                    q.pop_front();
                } else {
                    break;
                }
            }
            q.iter()
                .find(|c| pts_ms >= c.start_ms && pts_ms <= c.end_ms)
                .map(|c| c.text.clone())
        };

        if let Some(txt) = active_text {
            let cached_strip = { render_cache.lock().await.get(&txt).cloned() };
            let strip = match cached_strip {
                Some(s) => Some(s),
                None => {
                    // Render synchronously on rare cache miss (up to ~90ms once)
                    let rendered = render_cue_strip(&tmp_dir, cfg.w, strip_h, &txt)
                        .await
                        .map(Arc::new);
                    if let Some(ref s) = rendered {
                        let mut c = render_cache.lock().await;
                        if c.len() >= MAX_RENDER_CACHE
                            && let Some(old_k) = c.keys().next().cloned()
                        {
                            c.remove(&old_k);
                        }
                        c.insert(txt, s.clone());
                    }
                    rendered
                }
            };
            if let Some(ref strip) = strip {
                blend_yuva420p_onto_yuv420p(&mut frame_buf, cfg.w, cfg.h, y_offset, strip);
            }
        }

        if out.write_all(&frame_buf).await.is_err() {
            break;
        }
    }

    let _ = child.kill().await;
    sub_task.abort();
    Ok(())
}

async fn render_cue_strip(
    tmp_dir: &Path,
    w: usize,
    h: usize,
    text: &str,
) -> Option<RenderedStrip> {
    if text.trim().is_empty() {
        return None;
    }
    let id = &uuid::Uuid::new_v4().simple().to_string()[..8];
    let txt_path = tmp_dir.join(format!("cue_{id}.txt"));
    tokio::fs::write(&txt_path, text).await.ok()?;

    let font_arg = if let Some(fp) = resolve_vazirmatn_font_path() {
        let escaped = fp.to_string_lossy().replace(':', "\\:");
        format!("fontfile={escaped}")
    } else {
        String::from("font=Vazirmatn")
    };
    let font_size = ((h as f32 * 0.21).round() as usize).clamp(16, 30);
    let txt_escaped = txt_path.to_string_lossy().replace(':', "\\:");
    let filter = format!(
        "{font_arg}:textfile='{txt_escaped}':text_align=C:fontsize={font_size}:line_spacing=4:\
         fontcolor=white:borderw=2:bordercolor=black:box=1:boxcolor=black@0.56:boxborderw=8:\
         x=(w-text_w)/2:y=h-text_h-10:text_shaping=1"
    );

    let out = tokio::time::timeout(
        Duration::from_secs(3),
        Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                &format!("color=c=black@0.0:s={w}x{h}:r=1:d=1,format=rgba"),
                "-vf",
                &format!("drawtext={filter}"),
                "-frames:v",
                "1",
                "-f",
                "rawvideo",
                "-pix_fmt",
                "yuva420p",
                "pipe:1",
            ])
            .output(),
    )
    .await
    .ok()?
    .ok()?;
    let _ = tokio::fs::remove_file(&txt_path).await;

    let y_len = w * h;
    let uv_len = (w / 2) * (h / 2);
    let expected = y_len + uv_len + uv_len + y_len;
    if !out.status.success() || out.stdout.len() != expected {
        return None;
    }

    let raw = out.stdout;
    let y_plane = raw[..y_len].to_vec();
    let u_plane = raw[y_len..y_len + uv_len].to_vec();
    let v_plane = raw[y_len + uv_len..y_len + 2 * uv_len].to_vec();
    let a_y = raw[y_len + 2 * uv_len..].to_vec();

    let mut min_y = h;
    let mut max_y = 0usize;
    let half_w = w / 2;
    let half_h = h / 2;
    let mut a_uv = vec![0u8; uv_len];

    for row in 0..h {
        let off = row * w;
        if a_y[off..off + w].iter().any(|&a| a > 0) {
            min_y = min_y.min(row);
            max_y = max_y.max(row + 1);
        }
    }
    if min_y >= max_y {
        return None;
    }

    for uy in 0..half_h {
        let r0 = (uy * 2) * w;
        let r1 = (uy * 2 + 1) * w;
        let u_row = uy * half_w;
        for ux in 0..half_w {
            let x0 = ux * 2;
            let sum = u16::from(a_y[r0 + x0])
                + u16::from(a_y[r0 + x0 + 1])
                + u16::from(a_y[r1 + x0])
                + u16::from(a_y[r1 + x0 + 1]);
            a_uv[u_row + ux] = (sum / 4) as u8;
        }
    }

    Some(RenderedStrip {
        w,
        h,
        y_plane,
        u_plane,
        v_plane,
        a_y,
        a_uv,
        min_y,
        max_y,
    })
}

fn blend_yuva420p_onto_yuv420p(
    frame: &mut [u8],
    w: usize,
    h: usize,
    y_offset: usize,
    strip: &RenderedStrip,
) {
    if strip.w != w || y_offset + strip.h > h || strip.min_y >= strip.max_y {
        return;
    }
    let y_total = w * h;
    let uv_total = (w / 2) * (h / 2);
    let (dst_y_all, rest) = frame.split_at_mut(y_total);
    let (dst_u_all, dst_v_all) = rest.split_at_mut(uv_total);

    for sy in strip.min_y..strip.max_y {
        let src_row = sy * w;
        let dst_row = (y_offset + sy) * w;
        for sx in 0..w {
            let a = strip.a_y[src_row + sx];
            if a == 0 {
                continue;
            }
            if a == 255 {
                dst_y_all[dst_row + sx] = strip.y_plane[src_row + sx];
            } else {
                let a16 = u16::from(a);
                let inv = 255 - a16;
                let blended = (u16::from(strip.y_plane[src_row + sx]) * a16
                    + u16::from(dst_y_all[dst_row + sx]) * inv
                    + 127)
                    / 255;
                dst_y_all[dst_row + sx] = blended as u8;
            }
        }
    }

    let half_w = w / 2;
    let uv_y_off = y_offset / 2;
    let uv_min = strip.min_y / 2;
    let uv_max = strip.max_y.div_ceil(2).min(strip.h / 2);

    for uy in uv_min..uv_max {
        let src_row = uy * half_w;
        let dst_row = (uv_y_off + uy) * half_w;
        for ux in 0..half_w {
            let a = strip.a_uv[src_row + ux];
            if a == 0 {
                continue;
            }
            let a16 = u16::from(a);
            let inv = 255 - a16;
            let dst_i = dst_row + ux;
            let src_i = src_row + ux;
            dst_u_all[dst_i] = ((u16::from(strip.u_plane[src_i]) * a16
                + u16::from(dst_u_all[dst_i]) * inv
                + 127)
                / 255) as u8;
            dst_v_all[dst_i] = ((u16::from(strip.v_plane[src_i]) * a16
                + u16::from(dst_v_all[dst_i]) * inv
                + 127)
                / 255) as u8;
        }
    }
}

pub fn parse_srt_block(raw: &str) -> Option<SrtCue> {
    let mut lines = raw.lines().map(str::trim).filter(|l| !l.is_empty());
    let first = lines.next()?;
    let timing_line = if first.contains("-->") {
        first
    } else {
        lines.next()?
    };
    let (start_str, end_str) = timing_line.split_once("-->")?;
    let start_ms = parse_timestamp_ms(start_str.trim())?;
    let end_ms = parse_timestamp_ms(end_str.split_whitespace().next()?.trim())?;
    let body: Vec<&str> = lines.collect();
    let cleaned = clean_subtitle_text(&body.join("\n"));
    if cleaned.is_empty() || end_ms <= start_ms {
        return None;
    }
    Some(SrtCue {
        start_ms,
        end_ms,
        text: cleaned,
    })
}

fn parse_timestamp_ms(ts: &str) -> Option<u64> {
    let normalized = ts.replace(',', ".");
    let (hms, ms_part) = normalized.rsplit_once('.')?;
    let mut parts = hms.split(':');
    let h: u64 = parts.next()?.parse().ok()?;
    let m: u64 = parts.next()?.parse().ok()?;
    let s: u64 = parts.next()?.parse().ok()?;
    let ms_digits: String = ms_part.chars().take(3).collect();
    let ms: u64 = ms_digits.parse().ok()?;
    Some((h * 3600 + m * 60 + s) * 1000 + ms)
}

pub fn clean_subtitle_text(raw: &str) -> String {
    let mut no_tags = String::with_capacity(raw.len());
    let mut in_angle = false;
    let mut in_brace = false;
    for ch in raw.chars() {
        match ch {
            '<' => in_angle = true,
            '>' if in_angle => in_angle = false,
            '{' => in_brace = true,
            '}' if in_brace => in_brace = false,
            _ if !in_angle && !in_brace => no_tags.push(ch),
            _ => {}
        }
    }
    let decoded = no_tags
        .replace("&nbsp;", " ")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("\\N", "\n")
        .replace("\\n", "\n");

    let mut lines: Vec<String> = Vec::new();
    for raw_line in decoded.lines() {
        let collapsed: Vec<&str> = raw_line.split_whitespace().collect();
        if collapsed.is_empty() {
            continue;
        }
        let line = collapsed.join(" ");
        if line.chars().count() <= 46 {
            lines.push(line);
        } else {
            let mut cur = String::new();
            for word in collapsed {
                let word_len = word.chars().count();
                let cur_len = cur.chars().count();
                if !cur.is_empty() && cur_len + 1 + word_len > 44 {
                    lines.push(cur);
                    cur = word.to_string();
                } else {
                    if !cur.is_empty() {
                        cur.push(' ');
                    }
                    cur.push_str(word);
                }
            }
            if !cur.is_empty() {
                lines.push(cur);
            }
        }
    }
    if lines.len() > 3 {
        lines.truncate(3);
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_srt_and_strips_ass_and_html_tags() {
        let block = "3\r\n00:01:15,271 --> 00:01:18,351\r\n<font face=\"Digi Hilan\" size=\"135\"><b>{\\an8}یک داستان کریسمسی</b></font>\r\n« @MyGolchindl »";
        let cue = parse_srt_block(block).expect("valid srt block");
        assert_eq!(cue.start_ms, 75_271);
        assert_eq!(cue.end_ms, 78_351);
        assert!(cue.text.contains("یک داستان کریسمسی"));
        assert!(!cue.text.contains("<font"));
        assert!(!cue.text.contains("{\\an8}"));
    }

    #[test]
    fn blends_transparent_and_opaque_strip_without_clobbering_top() {
        let w = 4usize;
        let h = 4usize;
        let mut frame = vec![10u8; w * h + 2 * (w / 2) * (h / 2)];
        let strip = RenderedStrip {
            w,
            h: 2,
            y_plane: vec![200u8; w * 2],
            u_plane: vec![210u8; w / 2],
            v_plane: vec![220u8; w / 2],
            a_y: vec![0, 255, 0, 0, 255, 128, 0, 0],
            a_uv: vec![255, 0],
            min_y: 0,
            max_y: 2,
        };
        blend_yuva420p_onto_yuv420p(&mut frame, w, h, 2, &strip);
        // Top rows untouched
        assert_eq!(&frame[..w * 2], &[10u8; 8]);
        // Bottom row pixel (x=1, sy=0) opaque 200, (x=0, sy=0) unchanged 10
        assert_eq!(frame[2 * w], 10);
        assert_eq!(frame[2 * w + 1], 200);
        assert_eq!(frame[3 * w], 200);
    }

    #[test]
    fn resolves_vazirmatn_font_with_fallback_order() {
        let temp_root = std::env::temp_dir().join(format!(
            "sp_font_test_{}_{}",
            std::process::id(),
            &uuid::Uuid::new_v4().simple().to_string()[..8]
        ));
        let local_font_dir = temp_root.join("assets/fonts");
        std::fs::create_dir_all(&local_font_dir).unwrap();
        let local_font = local_font_dir.join("Vazirmatn-Bold.ttf");
        std::fs::write(&local_font, b"dummy_ttf").unwrap();

        let fake_exe = temp_root.join("rust/bin/music-player-bot");
        let resolved = resolve_vazirmatn_font_from_roots(
            None,
            Some(&fake_exe),
            None,
            Path::new("/nonexistent/font.ttf"),
        );
        assert_eq!(resolved.as_deref(), Some(local_font.as_path()));

        let custom_file = temp_root.join("custom.ttf");
        std::fs::write(&custom_file, b"custom").unwrap();
        let resolved_custom = resolve_vazirmatn_font_from_roots(
            Some(custom_file.to_str().unwrap()),
            Some(&fake_exe),
            None,
            Path::new("/nonexistent/font.ttf"),
        );
        assert_eq!(resolved_custom.as_deref(), Some(custom_file.as_path()));

        let _ = std::fs::remove_dir_all(&temp_root);
        assert!(resolve_vazirmatn_font_path().is_some());
    }
}
