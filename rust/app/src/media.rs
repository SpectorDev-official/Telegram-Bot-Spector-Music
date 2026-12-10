use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchTrack {
    pub title: String,
    pub artist: String,
    pub url: String,
    pub image: Option<String>,
    pub duration: i64,
}

#[derive(Debug, Clone)]
pub struct DownloadedMedia {
    pub file_path: PathBuf,
    pub title: String,
    pub duration: i64,
}

pub async fn get_media_duration(file_path: &Path) -> f64 {
    let Ok(output) = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "default=noprint_wrappers=1:nokey=1",
        ])
        .arg(file_path)
        .output()
        .await
    else {
        return 0.0;
    };

    if !output.status.success() {
        return 0.0;
    }

    String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse::<f64>()
        .unwrap_or(0.0)
}

pub async fn download_image(http: &reqwest::Client, url: &str) -> Option<Vec<u8>> {
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return None;
    }
    let resp = tokio::time::timeout(Duration::from_secs(15), http.get(url).send())
        .await
        .ok()?
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let bytes = resp.bytes().await.ok()?;
    if bytes.is_empty() {
        return None;
    }
    Some(bytes.to_vec())
}

pub async fn ytdlp_search(prefix_query: &str) -> Result<Vec<SearchTrack>> {
    let mut cmd = Command::new("yt-dlp");
    cmd.args([
        "--quiet",
        "--no-warnings",
        "--flat-playlist",
        "--dump-single-json",
        "--socket-timeout",
        "10",
        "--skip-download",
        prefix_query,
    ])
    .kill_on_drop(true);

    let output = tokio::time::timeout(Duration::from_secs(25), cmd.output())
        .await
        .map_err(|_| anyhow!("yt-dlp search timed out for {prefix_query}"))?
        .context("Failed to execute yt-dlp search")?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(anyhow!("yt-dlp search failed: {}", stderr.trim()));
    }

    let info: Value =
        serde_json::from_slice(&output.stdout).context("Invalid JSON from yt-dlp search")?;
    let is_yt = prefix_query.starts_with("ytsearch");
    let entries = info
        .get("entries")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let mut results = Vec::new();
    for entry in entries {
        if entry.is_null() {
            continue;
        }
        let mut url = if is_yt {
            entry
                .get("url")
                .or_else(|| entry.get("webpage_url"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        } else {
            entry
                .get("webpage_url")
                .or_else(|| entry.get("url"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        let vid = entry
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();

        if is_yt {
            if url.contains("/channel/") || url.contains("/@") || url.contains("/playlist") {
                continue;
            }
            if !url.starts_with("http") && !vid.is_empty() {
                url = format!("https://www.youtube.com/watch?v={vid}");
            }
            if !url.contains("watch?v=") && !url.contains("youtu.be/") {
                continue;
            }
        }

        let mut thumb = entry
            .get("thumbnail")
            .and_then(Value::as_str)
            .map(str::to_string);
        if thumb.is_none()
            && let Some(thumbs) = entry.get("thumbnails").and_then(Value::as_array)
        {
            thumb = thumbs
                .last()
                .and_then(|t| t.get("url"))
                .and_then(Value::as_str)
                .map(str::to_string);
        }
        if thumb.is_none() && is_yt && !vid.is_empty() {
            thumb = Some(format!("https://i.ytimg.com/vi/{vid}/hqdefault.jpg"));
        }

        let title = entry
            .get("title")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("بدون عنوان")
            .to_string();
        let artist = entry
            .get("uploader")
            .or_else(|| entry.get("channel"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("نامشخص")
            .to_string();
        let duration = entry
            .get("duration")
            .and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f as i64)))
            .unwrap_or(0);

        results.push(SearchTrack {
            title,
            artist,
            url,
            image: thumb,
            duration,
        });
    }

    Ok(results)
}

pub async fn ytdlp_download(
    media_url: &str,
    out_base: &Path,
    video_mode: bool,
) -> Result<DownloadedMedia> {
    let out_tmpl = format!("{}.%(ext)s", out_base.display());
    let mut cmd = Command::new("yt-dlp");
    cmd.args([
        "--quiet",
        "--no-warnings",
        "--socket-timeout",
        "20",
        "--no-playlist",
        "--print-json",
    ]);

    if video_mode {
        let fmt = "bestvideo[height<=720][vcodec^=avc]+bestaudio[ext=m4a]/bestvideo[height<=720][ext=mp4]+bestaudio[ext=m4a]/bestvideo[height<=720]+bestaudio/best[height<=720]/bv*+ba/b";
        cmd.args(["--format", fmt, "--merge-output-format", "mp4"]);
    } else {
        cmd.args(["--format", "bestaudio/best"]);
    }

    cmd.args(["-o", &out_tmpl, media_url]).kill_on_drop(true);

    let output = tokio::time::timeout(Duration::from_secs(180), cmd.output())
        .await
        .map_err(|_| anyhow!("yt-dlp download timed out"))?
        .context("Failed to execute yt-dlp download")?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(anyhow!("yt-dlp download failed: {}", stderr.trim()));
    }

    let stdout_str = String::from_utf8_lossy(&output.stdout);
    let json_line = stdout_str
        .lines()
        .rev()
        .find(|line| line.trim_start().starts_with('{'))
        .unwrap_or("{}");
    let info: Value = serde_json::from_str(json_line).unwrap_or(Value::Object(Default::default()));

    let mut candidate_path = info
        .get("requested_downloads")
        .and_then(Value::as_array)
        .and_then(|arr| arr.first())
        .and_then(|item| item.get("filepath"))
        .and_then(Value::as_str)
        .or_else(|| info.get("_filename").and_then(Value::as_str))
        .map(PathBuf::from);

    if candidate_path.as_ref().is_none_or(|p| !p.exists()) {
        let mp4_path = PathBuf::from(format!("{}.mp4", out_base.display()));
        if mp4_path.exists() {
            candidate_path = Some(mp4_path);
        } else {
            candidate_path = find_downloaded_candidate(out_base);
        }
    }

    let file_path = candidate_path
        .filter(|p| p.exists())
        .ok_or_else(|| anyhow!("Downloaded file not found for {}", out_base.display()))?;

    let title = info
        .get("title")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("رسانه ناشناس")
        .to_string();
    let duration = info
        .get("duration")
        .and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f as i64)))
        .unwrap_or(0);
    Ok(DownloadedMedia {
        file_path,
        title,
        duration,
    })
}

fn find_downloaded_candidate(out_base: &Path) -> Option<PathBuf> {
    let parent = out_base.parent()?;
    let stem = out_base.file_name()?.to_string_lossy();
    let prefix = format!("{stem}.");
    let entries = fs::read_dir(parent).ok()?;
    for entry in entries.flatten() {
        let p = entry.path();
        if let Some(name) = p.file_name().map(|n| n.to_string_lossy())
            && name.starts_with(&prefix)
            && !name.ends_with(".part")
            && !name.ends_with(".ytdl")
            && p.is_file()
        {
            return Some(p);
        }
    }
    None
}

pub async fn ensure_silence_audio(path: &Path) -> Result<()> {
    if path.exists() {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let status = Command::new("ffmpeg")
        .args([
            "-y",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "anullsrc=r=48000:cl=stereo",
            "-t",
            "1",
            "-q:a",
            "9",
            "-acodec",
            "libmp3lame",
        ])
        .arg(path)
        .status()
        .await
        .context("Failed to execute ffmpeg for silence.mp3")?;
    if !status.success() {
        return Err(anyhow!(
            "ffmpeg exited with non-zero status generating silence.mp3"
        ));
    }
    Ok(())
}
