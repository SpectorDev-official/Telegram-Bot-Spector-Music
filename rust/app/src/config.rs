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
}
