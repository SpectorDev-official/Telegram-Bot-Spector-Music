use std::path::Path;

use anyhow::{Context, Result, anyhow};
use base64::{Engine as _, engine::general_purpose};
use ferogram_session::{
    CachedPeer, ChannelKind, DcEntry, DcFlags, PersistedSession, UpdatesStateSnap,
};
use rusqlite::Connection;
use tracing::{info, warn};

fn default_dc_addr(dc_id: i32, server_address: Option<&str>, port: Option<i64>) -> String {
    let p = port.filter(|&v| v > 0).unwrap_or(443);
    if let Some(ip) = server_address
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "0.0.0.0")
    {
        if ip.contains(':') && !ip.starts_with('[') {
            return format!("[{ip}]:{p}");
        }
        return format!("{ip}:{p}");
    }
    let ip = match dc_id {
        1 => "149.154.175.53",
        2 => "149.154.167.51",
        3 => "149.154.175.100",
        4 => "149.154.167.91",
        5 => "91.108.56.130",
        _ => "149.154.167.51",
    };
    format!("{ip}:{p}")
}

pub fn migrate_pyrogram_sqlite_if_needed(sqlite_path: &Path, ferogram_path: &Path) -> Result<bool> {
    if ferogram_path.exists() {
        return Ok(false);
    }
    if !sqlite_path.exists() {
        return Ok(false);
    }

    let persisted = read_pyrogram_sqlite(sqlite_path)?;
    persisted.save_owner_only(ferogram_path).with_context(|| {
        format!(
            "Failed to write migrated session {}",
            ferogram_path.display()
        )
    })?;

    info!(
        src = %sqlite_path.display(),
        dst = %ferogram_path.display(),
        dc_id = persisted.home_dc_id,
        peers = persisted.peers.len(),
        "Migrated Pyrogram SQLite session to ferogram binary session"
    );
    Ok(true)
}

pub fn read_pyrogram_sqlite(sqlite_path: &Path) -> Result<PersistedSession> {
    let conn = Connection::open(sqlite_path).with_context(|| {
        format!(
            "Failed to open Pyrogram sqlite session {}",
            sqlite_path.display()
        )
    })?;

    // Check which columns exist on `sessions` because older/newer Pyrogram builds differ slightly.
    let mut cols = Vec::new();
    {
        let mut stmt = conn.prepare("PRAGMA table_info(sessions)")?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(1))?;
        for col in rows.flatten() {
            cols.push(col);
        }
    }

    let has_server_addr = cols.iter().any(|c| c == "server_address");
    let has_port = cols.iter().any(|c| c == "port");

    let sql = if has_server_addr && has_port {
        "SELECT dc_id, server_address, port, auth_key FROM sessions LIMIT 1"
    } else {
        "SELECT dc_id, NULL, NULL, auth_key FROM sessions LIMIT 1"
    };

    let (dc_id, server_address, port, auth_key_vec): (i32, Option<String>, Option<i64>, Vec<u8>) =
        conn.query_row(sql, [], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .with_context(|| {
            format!(
                "Pyrogram session {} does not contain a valid `sessions` row",
                sqlite_path.display()
            )
        })?;

    if auth_key_vec.len() != 256 {
        return Err(anyhow!(
            "Expected 256-byte MTProto auth_key in {}, found {} bytes",
            sqlite_path.display(),
            auth_key_vec.len()
        ));
    }

    let mut auth_key = [0u8; 256];
    auth_key.copy_from_slice(&auth_key_vec);

    let addr = default_dc_addr(dc_id, server_address.as_deref(), port);

    let mut peers = Vec::new();
    if let Ok(mut stmt) =
        conn.prepare("SELECT id, access_hash, type FROM peers WHERE access_hash IS NOT NULL")
        && let Ok(rows) = stmt.query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, Option<i64>>(1)?,
                row.get::<_, String>(2)?,
            ))
        })
    {
        for row in rows.flatten() {
            let (raw_id, access_hash_opt, peer_type) = row;
            let access_hash = access_hash_opt.unwrap_or(0);
            if let Some(cached) = convert_pyrogram_peer(raw_id, access_hash, &peer_type) {
                peers.push(cached);
            }
        }
    } else {
        warn!(
            path = %sqlite_path.display(),
            "Skipping peers migration table; proceeding with auth_key only"
        );
    }

    Ok(PersistedSession {
        home_dc_id: dc_id,
        dcs: vec![DcEntry {
            dc_id,
            addr,
            auth_key: Some(auth_key),
            first_salt: 0,
            time_offset: 0,
            flags: DcFlags::NONE,
        }],
        updates_state: UpdatesStateSnap::default(),
        peers,
        min_peers: Vec::new(),
        future_auth_token: None,
    })
}

/// Converts a legacy Pyrogram v1/v2 or Telethon string session into a `ferogram` `PersistedSession`.
pub fn decode_legacy_session_string(raw: &str) -> Result<PersistedSession> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(anyhow!("Empty session string"));
    }

    // Telethon StringSession v1: '1' + urlsafe base64(dc_id(1) + ip(4|16) + port(2) + auth_key(256))
    if let Some(rest) = trimmed.strip_prefix('1')
        && let Ok(bytes) = decode_b64_flexible(rest)
        && (bytes.len() == 263 || bytes.len() == 275)
    {
        let dc_id = i32::from(bytes[0]);
        let (addr, key_start) = if bytes.len() == 263 {
            let ip = std::net::Ipv4Addr::new(bytes[1], bytes[2], bytes[3], bytes[4]);
            let port = i64::from(u16::from_be_bytes([bytes[5], bytes[6]]));
            (default_dc_addr(dc_id, Some(&ip.to_string()), Some(port)), 7usize)
        } else {
            let octets: [u8; 16] = bytes[1..17].try_into().unwrap();
            let ip = std::net::Ipv6Addr::from(octets);
            let port = i64::from(u16::from_be_bytes([bytes[17], bytes[18]]));
            (default_dc_addr(dc_id, Some(&ip.to_string()), Some(port)), 19usize)
        };
        let mut auth_key = [0u8; 256];
        auth_key.copy_from_slice(&bytes[key_start..key_start + 256]);
        return Ok(PersistedSession {
            home_dc_id: dc_id,
            dcs: vec![DcEntry {
                dc_id,
                addr,
                auth_key: Some(auth_key),
                first_salt: 0,
                time_offset: 0,
                flags: DcFlags::NONE,
            }],
            updates_state: UpdatesStateSnap::default(),
            peers: Vec::new(),
            min_peers: Vec::new(),
            future_auth_token: None,
        });
    }

    // Pyrogram v2 (271 bytes: >BI?256sQ?) or v1 (267 bytes: >B?256sQ?)
    let bytes = decode_b64_flexible(trimmed)
        .context("Session string is neither ferogram nor valid base64")?;
    let (dc_id, test_mode, key_start) = if bytes.len() == 271 {
        (i32::from(bytes[0]), bytes[5] != 0, 6usize)
    } else if bytes.len() == 267 {
        (i32::from(bytes[0]), bytes[1] != 0, 2usize)
    } else {
        return Err(anyhow!(
            "Unsupported session string binary length: {} bytes",
            bytes.len()
        ));
    };
    if test_mode {
        return Err(anyhow!("Test-mode Telegram sessions are not supported"));
    }
    let mut auth_key = [0u8; 256];
    auth_key.copy_from_slice(&bytes[key_start..key_start + 256]);
    Ok(PersistedSession {
        home_dc_id: dc_id,
        dcs: vec![DcEntry {
            dc_id,
            addr: default_dc_addr(dc_id, None, None),
            auth_key: Some(auth_key),
            first_salt: 0,
            time_offset: 0,
            flags: DcFlags::NONE,
        }],
        updates_state: UpdatesStateSnap::default(),
        peers: Vec::new(),
        min_peers: Vec::new(),
        future_auth_token: None,
    })
}

fn decode_b64_flexible(s: &str) -> Result<Vec<u8>> {
    general_purpose::URL_SAFE_NO_PAD
        .decode(s)
        .or_else(|_| general_purpose::URL_SAFE.decode(s))
        .or_else(|_| general_purpose::STANDARD_NO_PAD.decode(s))
        .or_else(|_| general_purpose::STANDARD.decode(s))
        .map_err(|e| anyhow!("{e}"))
}

fn convert_pyrogram_peer(raw_id: i64, access_hash: i64, peer_type: &str) -> Option<CachedPeer> {
    let lower = peer_type.to_lowercase();
    if raw_id <= -1_000_000_000_000
        || lower == "channel"
        || lower == "supergroup"
        || lower == "forum"
    {
        let bare = if raw_id <= -1_000_000_000_000 {
            (-raw_id) - 1_000_000_000_000
        } else if raw_id < 0 {
            -raw_id
        } else {
            raw_id
        };
        if bare <= 0 {
            return None;
        }
        let kind = if lower == "channel" {
            Some(ChannelKind::Broadcast)
        } else {
            Some(ChannelKind::Megagroup)
        };
        Some(CachedPeer {
            id: bare,
            access_hash,
            is_channel: true,
            is_chat: false,
            channel_kind: kind,
            is_community: false,
        })
    } else if raw_id < 0 || lower == "chat" || lower == "group" {
        let bare = raw_id.abs();
        if bare <= 0 {
            return None;
        }
        Some(CachedPeer {
            id: bare,
            access_hash: 0,
            is_channel: false,
            is_chat: true,
            channel_kind: None,
            is_community: false,
        })
    } else if raw_id > 0 {
        Some(CachedPeer {
            id: raw_id,
            access_hash,
            is_channel: false,
            is_chat: false,
            channel_kind: None,
            is_community: false,
        })
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn migrates_synthetic_pyrogram_sqlite_to_ferogram_binary() {
        let dir = std::env::temp_dir().join(format!("mpb_sess_test_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let src = dir.join("test.session");
        let dst = dir.join("test.ferogram.session");

        let conn = Connection::open(&src).unwrap();
        conn.execute_batch(
            "CREATE TABLE sessions (dc_id INTEGER PRIMARY KEY, api_id INTEGER, test_mode INTEGER, auth_key BLOB, date INTEGER NOT NULL, user_id INTEGER, is_bot INTEGER);
             CREATE TABLE peers (id INTEGER PRIMARY KEY, access_hash INTEGER, type TEXT NOT NULL, username TEXT, phone_number TEXT, last_update_on INTEGER NOT NULL DEFAULT 0);"
        ).unwrap();

        let fake_key = vec![0x42u8; 256];
        conn.execute(
            "INSERT INTO sessions (dc_id, api_id, test_mode, auth_key, date, user_id, is_bot) VALUES (?1, ?2, 0, ?3, 1, 999, 1)",
            rusqlite::params![4i32, 35267485i32, fake_key],
        ).unwrap();
        conn.execute(
            "INSERT INTO peers (id, access_hash, type) VALUES (-1002111222333, 123456789, 'supergroup')",
            [],
        ).unwrap();
        drop(conn);

        let migrated = migrate_pyrogram_sqlite_if_needed(&src, &dst).unwrap();
        assert!(migrated);
        let loaded = PersistedSession::load(&dst).unwrap();
        assert_eq!(loaded.home_dc_id, 4);
        assert_eq!(loaded.dcs.len(), 1);
        assert_eq!(loaded.dcs[0].addr, "149.154.167.91:443");
        assert_eq!(loaded.dcs[0].auth_key, Some([0x42u8; 256]));
        assert_eq!(loaded.peers.len(), 1);
        assert_eq!(loaded.peers[0].id, 2111222333);
        assert!(loaded.peers[0].is_channel);
        assert_eq!(loaded.peers[0].channel_kind, Some(ChannelKind::Megagroup));

        // Second run is a no-op since destination exists
        assert!(!migrate_pyrogram_sqlite_if_needed(&src, &dst).unwrap());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn decodes_pyrogram_v2_and_telethon_string_sessions() {
        // Synthetic 271-byte Pyrogram v2 layout: >BI?256sQ?
        let mut raw = Vec::with_capacity(271);
        raw.push(4u8); // dc_id = 4
        raw.extend_from_slice(&35267485u32.to_be_bytes());
        raw.push(0u8); // test_mode = false
        raw.extend_from_slice(&[0x5Au8; 256]);
        raw.extend_from_slice(&7799530527u64.to_be_bytes());
        raw.push(0u8); // is_bot = false
        let pyro_str = general_purpose::URL_SAFE_NO_PAD.encode(&raw);

        let decoded = decode_legacy_session_string(&pyro_str).unwrap();
        assert_eq!(decoded.home_dc_id, 4);
        assert_eq!(decoded.dcs[0].addr, "149.154.167.91:443");
        assert_eq!(decoded.dcs[0].auth_key, Some([0x5Au8; 256]));

        // Synthetic Telethon StringSession v1 IPv4
        let mut th = Vec::with_capacity(263);
        th.push(1u8);
        th.extend_from_slice(&[149, 154, 175, 53]);
        th.extend_from_slice(&443u16.to_be_bytes());
        th.extend_from_slice(&[0x3Cu8; 256]);
        let th_str = format!("1{}", general_purpose::URL_SAFE_NO_PAD.encode(&th));
        let decoded_th = decode_legacy_session_string(&th_str).unwrap();
        assert_eq!(decoded_th.home_dc_id, 1);
        assert_eq!(decoded_th.dcs[0].addr, "149.154.175.53:443");
        assert_eq!(decoded_th.dcs[0].auth_key, Some([0x3Cu8; 256]));
    }
}
