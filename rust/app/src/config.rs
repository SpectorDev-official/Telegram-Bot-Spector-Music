use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow};

#[derive(Clone)]
pub struct Config {
    pub root_dir: PathBuf,
    pub assets_dir: PathBuf,
    pub downloads_dir: PathBuf,
    pub sessions_dir: PathBuf,
    pub api_id: i32,
    pub api_hash: String,
    pub bot_token: String,
    pub sudo_id: i64,
    pub mongo_db_uri: String,
    pub log_group_id: i64,
    pub helper_username: String,
    pub session_string: String,
    pub support_group_url: String,
    pub channel_url: String,
    pub author_url: String,
    pub cinema_relay_url: String,
    pub movra_api_url: String,
    pub movra_license_key: String,
    pub vc_video_max_width: i16,
    pub vc_video_max_height: i16,
    pub vc_video_fps: u8,
    pub max_concurrent_video_vc: usize,
    pub max_concurrent_audio_vc: usize,
    pub max_concurrent_media_jobs: usize,
    pub cinema_cache_chat_id: i64,
}

impl fmt::Debug for Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Config")
            .field("root_dir", &self.root_dir)
            .field("assets_dir", &self.assets_dir)
            .field("downloads_dir", &self.downloads_dir)
            .field("sessions_dir", &self.sessions_dir)
            .field("api_id", &self.api_id)
            .field("api_hash", &"[REDACTED]")
            .field("bot_token", &"[REDACTED]")
            .field("sudo_id", &self.sudo_id)
            .field("mongo_db_uri", &self.mongo_db_uri)
            .field("log_group_id", &self.log_group_id)
            .field("helper_username", &self.helper_username)
            .field(
                "session_string",
                &if self.session_string.is_empty() {
                    ""
                } else {
                    "[REDACTED]"
                },
            )
            .field("support_group_url", &self.support_group_url)
            .field("channel_url", &self.channel_url)
            .field("author_url", &self.author_url)
            .field("cinema_relay_url", &self.cinema_relay_url)
            .field("movra_api_url", &self.movra_api_url)
            .field(
                "movra_license_key",
                &if self.movra_license_key.is_empty() {
                    ""
                } else {
                    "[REDACTED]"
                },
            )
            .field("vc_video_max_width", &self.vc_video_max_width)
            .field("vc_video_max_height", &self.vc_video_max_height)
            .field("vc_video_fps", &self.vc_video_fps)
            .field("max_concurrent_video_vc", &self.max_concurrent_video_vc)
            .field("max_concurrent_audio_vc", &self.max_concurrent_audio_vc)
            .field("max_concurrent_media_jobs", &self.max_concurrent_media_jobs)
            .field("cinema_cache_chat_id", &self.cinema_cache_chat_id)
            .finish()
    }
}

impl Config {
    pub fn load() -> Result<Self> {
        let root_dir = resolve_root_dir()?;
        let dotenv = parse_dotenv(&root_dir.join(".env"));

        let get_var = |key: &str| -> Option<String> {
            std::env::var(key).ok().or_else(|| dotenv.get(key).cloned())
        };

        let api_id: i32 = get_var("API_ID")
            .ok_or_else(|| anyhow!("Missing required environment variable API_ID"))?
            .trim()
            .parse()
            .context("Invalid API_ID integer")?;

        let api_hash = get_var("API_HASH")
            .filter(|s| !s.is_empty())
            .ok_or_else(|| anyhow!("Missing required environment variable API_HASH"))?;

        let bot_token = get_var("BOT_TOKEN")
            .filter(|s| !s.is_empty())
            .ok_or_else(|| anyhow!("Missing required environment variable BOT_TOKEN"))?;

        let sudo_id: i64 = get_var("SUDO_ID")
            .ok_or_else(|| anyhow!("Missing required environment variable SUDO_ID"))?
            .trim()
            .parse()
            .context("Invalid SUDO_ID integer")?;

        let mongo_db_uri = get_var("MONGO_DB_URI")
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| String::from("mongodb://127.0.0.1:27017"));

        let log_group_id = match get_var("LOG_GROUP_ID").filter(|s| !s.is_empty()) {
            Some(v) => v
                .trim()
                .parse::<i64>()
                .context("Invalid LOG_GROUP_ID integer")?,
            None => sudo_id,
        };

        let helper_username = get_var("HELPER_USERNAME").unwrap_or_default();
        let session_string = get_var("SESSION_STRING").unwrap_or_default();
        let support_group_url = get_var("SUPPORT_GROUP_URL")
            .unwrap_or_else(|| String::from("https://t.me/SpectorDevGp"));
        let channel_url =
            get_var("CHANNEL_URL").unwrap_or_else(|| String::from("https://t.me/SpectorDev"));
        let author_url =
            get_var("AUTHOR_URL").unwrap_or_else(|| String::from("https://t.me/SpectorDev"));
        let cinema_relay_url = normalize_cinema_relay_url(get_var("CINEMA_RELAY_URL"));
        let movra_api_url = get_var("MOVRA_API_URL").unwrap_or_default().trim().to_string();
        let movra_license_key = get_var("MOVRA_LICENSE_KEY").unwrap_or_default().trim().to_string();

        let parse_usize = |key: &str, default_val: usize, min_v: usize, max_v: usize| -> usize {
            get_var(key)
                .and_then(|v| v.trim().parse::<usize>().ok())
                .unwrap_or(default_val)
                .clamp(min_v, max_v)
        };
        let cpu_cores = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4);
        let default_video_vc = ((cpu_cores * 3) / 4).clamp(2, 8);
        let vc_video_max_width = parse_usize("VC_VIDEO_MAX_WIDTH", 854, 320, 1280) as i16;
        let vc_video_max_height = parse_usize("VC_VIDEO_MAX_HEIGHT", 480, 240, 720) as i16;
        let vc_video_fps = parse_usize("VC_VIDEO_FPS", 24, 10, 30) as u8;
        let max_concurrent_video_vc =
            parse_usize("MAX_CONCURRENT_VIDEO_VC", default_video_vc, 1, 64);
        let max_concurrent_audio_vc = parse_usize("MAX_CONCURRENT_AUDIO_VC", 200, 10, 2000);
        let max_concurrent_media_jobs = parse_usize("MAX_CONCURRENT_MEDIA_JOBS", 4, 1, 16);
        let cinema_cache_chat_id = get_var("CINEMA_CACHE_CHAT_ID")
            .and_then(|v| v.trim().parse::<i64>().ok())
            .unwrap_or(0);

        let assets_dir = root_dir.join("assets");
        let downloads_dir = root_dir.join("downloads");
        let sessions_dir = root_dir.join("sessions");

        Ok(Self {
            root_dir,
            assets_dir,
            downloads_dir,
            sessions_dir,
            api_id,
            api_hash,
            bot_token,
            sudo_id,
            mongo_db_uri,
            log_group_id,
            helper_username,
            session_string,
            support_group_url,
            channel_url,
            author_url,
            cinema_relay_url,
            movra_api_url,
            movra_license_key,
            vc_video_max_width,
            vc_video_max_height,
            vc_video_fps,
            max_concurrent_video_vc,
            max_concurrent_audio_vc,
            max_concurrent_media_jobs,
            cinema_cache_chat_id,
        })
    }

    pub fn ensure_runtime_dirs(&self) -> Result<()> {
        fs::create_dir_all(&self.downloads_dir)
            .with_context(|| format!("Failed to create {}", self.downloads_dir.display()))?;
        fs::create_dir_all(&self.sessions_dir)
            .with_context(|| format!("Failed to create {}", self.sessions_dir.display()))?;
        Ok(())
    }

    pub fn bot_sqlite_session_path(&self) -> PathBuf {
        self.sessions_dir.join("MusicBotSession.session")
    }

    pub fn helper_sqlite_session_path(&self) -> PathBuf {
        self.sessions_dir.join("HelperSession.session")
    }

    pub fn bot_ferogram_session_path(&self) -> PathBuf {
        self.sessions_dir.join("MusicBotSession.ferogram.session")
    }

    pub fn helper_ferogram_session_path(&self) -> PathBuf {
        self.sessions_dir.join("HelperSession.ferogram.session")
    }

    pub fn silence_audio_path(&self) -> PathBuf {
        self.assets_dir.join("silence.mp3")
    }

    pub fn default_video_profile(&self) -> tgcalls::VideoProfile {
        tgcalls::VideoProfile {
            max_width: self.vc_video_max_width,
            max_height: self.vc_video_max_height,
            fps: self.vc_video_fps,
            force_audio_only: false,
        }
    }

    pub fn eco_video_profile(&self) -> tgcalls::VideoProfile {
        tgcalls::VideoProfile::eco_360()
    }

    pub fn build_calls(&self, client: ferogram::Client) -> tgcalls::Calls {
        let calls = tgcalls::Calls::with_concurrency_limit(client, self.max_concurrent_audio_vc)
            .with_default_video_profile(self.default_video_profile());
        if let Ok(exe) = std::env::current_exe() {
            calls.with_subtitle_burner(exe)
        } else {
            calls
        }
    }
}

const DEFAULT_CINEMA_RELAY_URL: &str = "https://api.movra.my.id/MovraCinemaRelay/v1";

fn normalize_cinema_relay_url(raw: Option<String>) -> String {
    match raw {
        Some(v) => {
            let trimmed = v.trim().trim_end_matches('/');
            if trimmed.eq_ignore_ascii_case("off")
                || trimmed.eq_ignore_ascii_case("none")
                || trimmed.eq_ignore_ascii_case("disabled")
            {
                String::new()
            } else if trimmed.is_empty() {
                String::from(DEFAULT_CINEMA_RELAY_URL)
            } else {
                trimmed.to_string()
            }
        }
        None => String::from(DEFAULT_CINEMA_RELAY_URL),
    }
}

fn is_bot_root(dir: &Path) -> bool {
    dir.join("sessions").is_dir() || dir.join("assets").is_dir() || dir.join(".env").is_file()
}

fn resolve_root_dir() -> Result<PathBuf> {
    if let Ok(explicit) = std::env::var("BOT_ROOT_DIR")
        && !explicit.trim().is_empty()
    {
        return Ok(PathBuf::from(explicit));
    }

    if let Ok(cwd) = std::env::current_dir() {
        for candidate in [
            Some(cwd.as_path()),
            Some(cwd.join("MusicPlayerBot").as_path()),
        ]
        .into_iter()
        .flatten()
        {
            if is_bot_root(candidate) {
                return Ok(candidate.to_path_buf());
            }
        }
        let mut cursor = cwd.as_path();
        while let Some(parent) = cursor.parent() {
            if is_bot_root(parent) {
                return Ok(parent.to_path_buf());
            }
            cursor = parent;
        }
    }

    if let Ok(exe) = std::env::current_exe() {
        let mut cursor = exe.as_path();
        while let Some(parent) = cursor.parent() {
            if is_bot_root(parent) {
                return Ok(parent.to_path_buf());
            }
            cursor = parent;
        }
    }

    let manifest_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .ok_or_else(|| anyhow!("Could not determine MusicPlayerBot root directory"))?;
    Ok(manifest_root)
}

pub fn parse_dotenv(path: &Path) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let Ok(bytes) = fs::read(path) else {
        return map;
    };
    let text = String::from_utf8_lossy(&bytes);
    for raw in text.lines() {
        let mut line = raw.trim();
        if line.is_empty() || line.starts_with('#') || !line.contains('=') {
            continue;
        }
        if let Some(rest) = line.strip_prefix("export ") {
            line = rest.trim();
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim();
        let parsed = match shlex::split(val) {
            Some(mut parts) if parts.len() == 1 => parts.remove(0),
            _ => val.trim_matches('"').trim_matches('\'').to_string(),
        };
        if !key.is_empty() {
            map.insert(key.to_string(), parsed);
        }
    }
    map
}

#[cfg(test)]
mod tests {
    use super::parse_dotenv;
    use std::fs;

    #[test]
    fn parses_dotenv_quotes_and_exports() {
        let dir = std::env::temp_dir().join(format!("mpb_env_test_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let env_path = dir.join(".env");
        fs::write(
            &env_path,
            "# comment\nexport API_ID=12345\nAPI_HASH=\"abc def\"\nBOT_TOKEN='111:AAA'\nEMPTY=\n",
        )
        .unwrap();

        let parsed = parse_dotenv(&env_path);
        assert_eq!(parsed.get("API_ID").map(String::as_str), Some("12345"));
        assert_eq!(parsed.get("API_HASH").map(String::as_str), Some("abc def"));
        assert_eq!(parsed.get("BOT_TOKEN").map(String::as_str), Some("111:AAA"));
        assert_eq!(parsed.get("EMPTY").map(String::as_str), Some(""));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn normalizes_cinema_relay_url_defaults_and_opt_out() {
        use super::{DEFAULT_CINEMA_RELAY_URL, normalize_cinema_relay_url};
        assert_eq!(normalize_cinema_relay_url(None), DEFAULT_CINEMA_RELAY_URL);
        assert_eq!(
            normalize_cinema_relay_url(Some(String::from("  "))),
            DEFAULT_CINEMA_RELAY_URL
        );
        assert_eq!(
            normalize_cinema_relay_url(Some(String::from("https://example.com/relay/v1/"))),
            "https://example.com/relay/v1"
        );
        assert_eq!(
            normalize_cinema_relay_url(Some(String::from("off"))),
            ""
        );
    }
}
