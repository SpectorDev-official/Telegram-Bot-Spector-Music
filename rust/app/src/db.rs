use std::collections::HashMap;
use std::time::Duration;

use anyhow::{Context, Result};
use bson::{Bson, DateTime as BsonDateTime, Document, doc};
use futures::TryStreamExt;
use mongodb::{Client, Collection, options::ClientOptions};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct QueueItem {
    pub path: String,
    pub title: String,
    pub duration: i64,
    #[serde(default)]
    pub has_video: bool,
    #[serde(rename = "type", default)]
    pub track_type: String,
    #[serde(default)]
    pub requester_id: Option<i64>,
    #[serde(default)]
    pub requester_name: Option<String>,
    #[serde(default)]
    pub size_str: Option<String>,
    #[serde(default)]
    pub download_url: Option<String>,
    #[serde(default)]
    pub file_id: Option<String>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GroupDoc {
    #[serde(rename = "_id")]
    pub id: i64,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub queue_mode: bool,
    #[serde(default)]
    pub queue: Vec<QueueItem>,
    #[serde(default)]
    pub player_admins: Vec<i64>,
    #[serde(default)]
    pub player_vices: Vec<i64>,
    #[serde(default)]
    pub preferred_helper_id: Option<i64>,
    #[serde(default)]
    pub voice_stats: HashMap<String, i64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HelperAccountDoc {
    #[serde(rename = "_id")]
    pub user_id: i64,
    #[serde(default)]
    pub first_name: String,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub phone_masked: Option<String>,
    #[serde(default)]
    pub session_file: String,
    #[serde(default)]
    pub session_string: Option<String>,
    #[serde(default)]
    pub is_primary: bool,
    #[serde(default = "default_true")]
    pub is_enabled: bool,
    #[serde(default)]
    pub added_by: i64,
    #[serde(default)]
    pub added_at: i64,
    #[serde(default)]
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FsubChannel {
    pub id: String,
    pub chat_id: i64,
    pub link: String,
    pub title: String,
}

#[derive(Debug, Clone, Default)]
pub struct FsubSettings {
    pub is_active: bool,
    pub channels: Vec<FsubChannel>,
}

#[derive(Debug, Clone, Default)]
pub struct InstallSettings {
    pub limit_count: i64,
    pub limit_active: bool,
    pub auto_leave: bool,
}

#[derive(Debug, Clone)]
pub struct ModuleSettings {
    pub yt: bool,
    pub mz: bool,
    pub md: bool,
}

impl Default for ModuleSettings {
    fn default() -> Self {
        Self {
            yt: true,
            mz: true,
            md: true,
        }
    }
}

#[derive(Debug, Clone)]
pub struct GlobalCover {
    pub media_type: String, // "photo" | "animation"
    pub file_id: Option<String>,
    pub local_path: Option<String>,
}

#[derive(Debug, Clone)]
pub struct KickedGroupDoc {
    pub id: i64,
    pub title: String,
    pub left_date: Option<BsonDateTime>,
}

#[derive(Clone)]
pub struct Database {
    pub groups: Collection<Document>,
    pub settings: Collection<Document>,
    pub users: Collection<Document>,
    pub kicked_groups: Collection<Document>,
    pub helpers: Collection<Document>,
    db: mongodb::Database,
}

impl Database {
    pub async fn connect(uri: &str) -> Result<Self> {
        let mut options = ClientOptions::parse(uri)
            .await
            .with_context(|| format!("Failed to parse MongoDB URI {uri}"))?;
        options.server_selection_timeout = Some(Duration::from_secs(5));
        let client = Client::with_options(options)?;
        let db = client.database("MusicBotDB");
        db.run_command(doc! { "ping": 1 })
            .await
            .with_context(|| format!("Failed to connect to MongoDB at {uri}"))?;

        Ok(Self {
            groups: db.collection("groups"),
            settings: db.collection("settings"),
            users: db.collection("users"),
            kicked_groups: db.collection("kicked_groups"),
            helpers: db.collection("helpers"),
            db,
        })
    }

    pub async fn ping(&self) -> Result<()> {
        self.db.run_command(doc! { "ping": 1 }).await?;
        Ok(())
    }

    pub async fn get_group(&self, chat_id: i64) -> Result<Option<GroupDoc>> {
        let Some(doc) = self.groups.find_one(doc! { "_id": chat_id }).await? else {
            return Ok(None);
        };
        Ok(Some(parse_group_doc(&doc)))
    }

    pub async fn is_group_installed(&self, chat_id: i64) -> bool {
        matches!(
            self.groups.find_one(doc! { "_id": chat_id }).await,
            Ok(Some(_))
        )
    }

    pub async fn insert_group(&self, group: &GroupDoc) -> Result<()> {
        let queue_bson: Vec<Bson> = group
            .queue
            .iter()
            .filter_map(|item| bson::to_bson(item).ok())
            .collect();
        let mut doc = doc! {
            "_id": group.id,
            "title": &group.title,
            "queue_mode": group.queue_mode,
            "queue": queue_bson,
            "player_admins": &group.player_admins,
            "player_vices": &group.player_vices,
            "voice_stats": doc! {},
        };
        if let Some(hid) = group.preferred_helper_id {
            doc.insert("preferred_helper_id", hid);
        }
        self.groups.insert_one(doc).await?;
        Ok(())
    }

    pub async fn set_group_preferred_helper(
        &self,
        chat_id: i64,
        helper_id: Option<i64>,
    ) -> Result<()> {
        let update = match helper_id {
            Some(hid) => doc! { "$set": { "preferred_helper_id": hid } },
            None => doc! { "$unset": { "preferred_helper_id": "" } },
        };
        self.groups.update_one(doc! { "_id": chat_id }, update).await?;
        Ok(())
    }

    pub async fn delete_group(&self, chat_id: i64) -> Result<()> {
        self.groups.delete_one(doc! { "_id": chat_id }).await?;
        Ok(())
    }

    pub async fn count_groups(&self) -> Result<u64> {
        Ok(self.groups.count_documents(doc! {}).await?)
    }

    pub async fn list_group_ids(&self) -> Result<Vec<i64>> {
        let mut cursor = self
            .groups
            .find(doc! {})
            .projection(doc! { "_id": 1 })
            .await?;
        let mut ids = Vec::new();
        while let Some(d) = cursor.try_next().await? {
            if let Some(id) = bson_to_i64(d.get("_id")) {
                ids.push(id);
            }
        }
        Ok(ids)
    }

    pub async fn list_groups(&self) -> Result<Vec<GroupDoc>> {
        let mut cursor = self.groups.find(doc! {}).await?;
        let mut list = Vec::new();
        while let Some(d) = cursor.try_next().await? {
            list.push(parse_group_doc(&d));
        }
        Ok(list)
    }

    pub async fn set_group_queue_mode(&self, chat_id: i64, enabled: bool) -> Result<()> {
        self.groups
            .update_one(
                doc! { "_id": chat_id },
                doc! { "$set": { "queue_mode": enabled } },
            )
            .await?;
        Ok(())
    }

    pub async fn set_group_queue(&self, chat_id: i64, queue: &[QueueItem]) -> Result<()> {
        let arr: Vec<Bson> = queue
            .iter()
            .filter_map(|item| bson::to_bson(item).ok())
            .collect();
        self.groups
            .update_one(doc! { "_id": chat_id }, doc! { "$set": { "queue": arr } })
            .await?;
        Ok(())
    }

    pub async fn push_group_queue(&self, chat_id: i64, item: &QueueItem) -> Result<()> {
        let b = bson::to_bson(item)?;
        self.groups
            .update_one(doc! { "_id": chat_id }, doc! { "$push": { "queue": b } })
            .await?;
        Ok(())
    }

    pub async fn clear_group_queue(&self, chat_id: i64) -> Result<()> {
        self.groups
            .update_one(doc! { "_id": chat_id }, doc! { "$set": { "queue": [] } })
            .await?;
        Ok(())
    }

    pub async fn update_group_roles(
        &self,
        chat_id: i64,
        admins: Option<&[i64]>,
        vices: Option<&[i64]>,
    ) -> Result<()> {
        let mut set_doc = doc! {};
        if let Some(a) = admins {
            set_doc.insert("player_admins", a.to_vec());
        }
        if let Some(v) = vices {
            set_doc.insert("player_vices", v.to_vec());
        }
        self.groups
            .update_one(doc! { "_id": chat_id }, doc! { "$set": set_doc })
            .await?;
        Ok(())
    }

    pub async fn inc_voice_stats(&self, chat_id: i64, participant_ids: &[i64]) -> Result<()> {
        let mut inc_doc = doc! { "voice_stats.global_total": 5i64 };
        for uid in participant_ids {
            inc_doc.insert(format!("voice_stats.{uid}"), 5i64);
        }
        self.groups
            .update_one(doc! { "_id": chat_id }, doc! { "$inc": inc_doc })
            .await?;
        Ok(())
    }

    pub async fn record_kicked_group(&self, chat_id: i64, title: &str) -> Result<()> {
        self.kicked_groups
            .update_one(
                doc! { "_id": chat_id },
                doc! { "$set": { "title": title, "left_date": BsonDateTime::now() } },
            )
            .upsert(true)
            .await?;
        Ok(())
    }

    pub async fn list_kicked_groups(&self) -> Result<Vec<KickedGroupDoc>> {
        let mut cursor = self.kicked_groups.find(doc! {}).await?;
        let mut out = Vec::new();
        while let Some(d) = cursor.try_next().await? {
            let id = bson_to_i64(d.get("_id")).unwrap_or(0);
            let title = d.get_str("title").unwrap_or("نامشخص").to_string();
            let left_date = d.get_datetime("left_date").ok().copied();
            out.push(KickedGroupDoc {
                id,
                title,
                left_date,
            });
        }
        Ok(out)
    }

    pub async fn upsert_user(
        &self,
        user_id: i64,
        first_name: Option<&str>,
        username: Option<&str>,
    ) -> Result<()> {
        let mut set_doc = doc! {};
        match first_name {
            Some(f) => {
                set_doc.insert("first_name", f);
            }
            None => {
                set_doc.insert("first_name", Bson::Null);
            }
        }
        match username {
            Some(u) => {
                set_doc.insert("username", u);
            }
            None => {
                set_doc.insert("username", Bson::Null);
            }
        }
        self.users
            .update_one(doc! { "_id": user_id }, doc! { "$set": set_doc })
            .upsert(true)
            .await?;
        Ok(())
    }

    pub async fn count_users(&self) -> Result<u64> {
        Ok(self.users.count_documents(doc! {}).await?)
    }

    pub async fn list_user_ids(&self) -> Result<Vec<i64>> {
        let mut cursor = self
            .users
            .find(doc! {})
            .projection(doc! { "_id": 1 })
            .await?;
        let mut ids = Vec::new();
        while let Some(d) = cursor.try_next().await? {
            if let Some(id) = bson_to_i64(d.get("_id")) {
                ids.push(id);
            }
        }
        Ok(ids)
    }

    pub async fn get_id_list(&self, setting_id: &str, field: &str) -> Result<Vec<i64>> {
        let Some(d) = self.settings.find_one(doc! { "_id": setting_id }).await? else {
            return Ok(Vec::new());
        };
        Ok(extract_i64_array(d.get(field)))
    }

    pub async fn add_to_id_list(&self, setting_id: &str, field: &str, user_id: i64) -> Result<()> {
        self.settings
            .update_one(
                doc! { "_id": setting_id },
                doc! { "$addToSet": { field: user_id } },
            )
            .upsert(true)
            .await?;
        Ok(())
    }

    pub async fn pull_from_id_list(
        &self,
        setting_id: &str,
        field: &str,
        user_id: i64,
    ) -> Result<()> {
        self.settings
            .update_one(
                doc! { "_id": setting_id },
                doc! { "$pull": { field: user_id } },
            )
            .await?;
        Ok(())
    }

    pub async fn is_sudo_system_active(&self) -> Result<bool> {
        let Some(d) = self
            .settings
            .find_one(doc! { "_id": "sudo_settings" })
            .await?
        else {
            return Ok(true);
        };
        Ok(d.get_bool("active").unwrap_or(true))
    }

    pub async fn set_sudo_system_active(&self, active: bool) -> Result<()> {
        self.settings
            .update_one(
                doc! { "_id": "sudo_settings" },
                doc! { "$set": { "active": active } },
            )
            .upsert(true)
            .await?;
        Ok(())
    }

    pub async fn get_install_settings(&self) -> Result<InstallSettings> {
        let Some(d) = self
            .settings
            .find_one(doc! { "_id": "install_settings" })
            .await?
        else {
            return Ok(InstallSettings::default());
        };
        Ok(InstallSettings {
            limit_count: bson_to_i64(d.get("limit_count")).unwrap_or(0),
            limit_active: d.get_bool("limit_active").unwrap_or(false),
            auto_leave: d.get_bool("auto_leave").unwrap_or(false),
        })
    }

    pub async fn set_install_limit_count(&self, limit_count: i64) -> Result<()> {
        self.settings
            .update_one(
                doc! { "_id": "install_settings" },
                doc! { "$set": { "limit_count": limit_count } },
            )
            .upsert(true)
            .await?;
        Ok(())
    }

    pub async fn set_install_limit_active(&self, active: bool) -> Result<()> {
        self.settings
            .update_one(
                doc! { "_id": "install_settings" },
                doc! { "$set": { "limit_active": active } },
            )
            .upsert(true)
            .await?;
        Ok(())
    }

    pub async fn set_install_auto_leave(&self, auto_leave: bool) -> Result<()> {
        self.settings
            .update_one(
                doc! { "_id": "install_settings" },
                doc! { "$set": { "auto_leave": auto_leave } },
            )
            .upsert(true)
            .await?;
        Ok(())
    }

    pub async fn get_min_member_limit(&self) -> Result<i64> {
        let Some(d) = self
            .settings
            .find_one(doc! { "_id": "min_member_settings" })
            .await?
        else {
            return Ok(0);
        };
        Ok(bson_to_i64(d.get("limit")).unwrap_or(0))
    }

    pub async fn set_min_member_limit(&self, limit: i64) -> Result<()> {
        self.settings
            .update_one(
                doc! { "_id": "min_member_settings" },
                doc! { "$set": { "limit": limit } },
            )
            .upsert(true)
            .await?;
        Ok(())
    }

    pub async fn get_module_settings(&self) -> Result<ModuleSettings> {
        let Some(d) = self
            .settings
            .find_one(doc! { "_id": "module_settings" })
            .await?
        else {
            return Ok(ModuleSettings::default());
        };
        Ok(ModuleSettings {
            yt: d.get_bool("yt").unwrap_or(true),
            mz: d.get_bool("mz").unwrap_or(true),
            md: d.get_bool("md").unwrap_or(true),
        })
    }

    pub async fn set_module_flag(&self, field: &str, value: bool) -> Result<()> {
        self.settings
            .update_one(
                doc! { "_id": "module_settings" },
                doc! { "$set": { field: value } },
            )
            .upsert(true)
            .await?;
        Ok(())
    }

    pub async fn get_fsub_settings(&self) -> Result<FsubSettings> {
        let Some(d) = self
            .settings
            .find_one(doc! { "_id": "fsub_settings" })
            .await?
        else {
            return Ok(FsubSettings::default());
        };
        let is_active = d.get_bool("is_active").unwrap_or(false);
        let mut channels = Vec::new();
        if let Some(Bson::Array(arr)) = d.get("channels") {
            for item in arr {
                if let Bson::Document(ch) = item {
                    let chat_id = bson_to_i64(ch.get("chat_id"))
                        .or_else(|| ch.get_str("id").ok().and_then(|s| s.parse::<i64>().ok()))
                        .unwrap_or(0);
                    let id = ch
                        .get_str("id")
                        .map(str::to_string)
                        .unwrap_or_else(|_| chat_id.to_string());
                    let link = ch.get_str("link").unwrap_or("").to_string();
                    let title = ch
                        .get_str("title")
                        .map(str::to_string)
                        .unwrap_or_else(|_| id.clone());
                    if chat_id != 0 {
                        channels.push(FsubChannel {
                            id,
                            chat_id,
                            link,
                            title,
                        });
                    }
                }
            }
        }
        Ok(FsubSettings {
            is_active,
            channels,
        })
    }

    pub async fn set_fsub_active(&self, active: bool) -> Result<()> {
        self.settings
            .update_one(
                doc! { "_id": "fsub_settings" },
                doc! { "$set": { "is_active": active } },
            )
            .upsert(true)
            .await?;
        Ok(())
    }

    pub async fn set_fsub_channels(
        &self,
        channels: &[FsubChannel],
        activate: Option<bool>,
    ) -> Result<()> {
        let arr: Vec<Bson> = channels
            .iter()
            .filter_map(|c| bson::to_bson(c).ok())
            .collect();
        let mut set_doc = doc! { "channels": arr };
        if let Some(active) = activate {
            set_doc.insert("is_active", active);
        }
        self.settings
            .update_one(doc! { "_id": "fsub_settings" }, doc! { "$set": set_doc })
            .upsert(true)
            .await?;
        Ok(())
    }

    pub async fn get_global_cover(&self) -> Result<Option<GlobalCover>> {
        let Some(d) = self
            .settings
            .find_one(doc! { "_id": "global_cover" })
            .await?
        else {
            return Ok(None);
        };
        let media_type = d.get_str("type").unwrap_or("photo").to_string();
        let file_id = d.get_str("file_id").ok().map(str::to_string);
        let local_path = d.get_str("local_path").ok().map(str::to_string);
        if file_id.is_none() && local_path.is_none() {
            return Ok(None);
        }
        Ok(Some(GlobalCover {
            media_type,
            file_id,
            local_path,
        }))
    }

    pub async fn set_global_cover(
        &self,
        media_type: &str,
        file_id: Option<&str>,
        local_path: Option<&str>,
    ) -> Result<()> {
        let mut set_doc = doc! { "type": media_type };
        if let Some(fid) = file_id {
            set_doc.insert("file_id", fid);
        }
        if let Some(lp) = local_path {
            set_doc.insert("local_path", lp);
        }
        self.settings
            .update_one(doc! { "_id": "global_cover" }, doc! { "$set": set_doc })
            .upsert(true)
            .await?;
        Ok(())
    }

    pub async fn upsert_helper(&self, helper: &HelperAccountDoc) -> Result<()> {
        let mut d = doc! {
            "_id": helper.user_id,
            "first_name": &helper.first_name,
            "session_file": &helper.session_file,
            "is_primary": helper.is_primary,
            "is_enabled": helper.is_enabled,
            "added_by": helper.added_by,
            "added_at": helper.added_at,
        };
        if let Some(ref u) = helper.username {
            d.insert("username", u);
        }
        if let Some(ref p) = helper.phone_masked {
            d.insert("phone_masked", p);
        }
        if let Some(ref s) = helper.session_string {
            d.insert("session_string", s);
        }
        if let Some(ref e) = helper.last_error {
            d.insert("last_error", e);
        }
        self.helpers
            .replace_one(doc! { "_id": helper.user_id }, d)
            .upsert(true)
            .await?;
        Ok(())
    }

    pub async fn list_helpers(&self) -> Result<Vec<HelperAccountDoc>> {
        let mut cursor = self.helpers.find(doc! {}).await?;
        let mut list = Vec::new();
        while let Some(d) = cursor.try_next().await? {
            if let Some(h) = parse_helper_doc(&d) {
                list.push(h);
            }
        }
        list.sort_by_key(|h| (!h.is_primary, h.added_at, h.user_id));
        Ok(list)
    }

    pub async fn get_helper(&self, user_id: i64) -> Result<Option<HelperAccountDoc>> {
        let Some(d) = self.helpers.find_one(doc! { "_id": user_id }).await? else {
            return Ok(None);
        };
        Ok(parse_helper_doc(&d))
    }

    pub async fn set_primary_helper(&self, user_id: i64) -> Result<()> {
        self.helpers
            .update_many(doc! {}, doc! { "$set": { "is_primary": false } })
            .await?;
        self.helpers
            .update_one(
                doc! { "_id": user_id },
                doc! { "$set": { "is_primary": true, "is_enabled": true } },
            )
            .await?;
        Ok(())
    }

    pub async fn set_helper_enabled(&self, user_id: i64, enabled: bool) -> Result<()> {
        self.helpers
            .update_one(
                doc! { "_id": user_id },
                doc! { "$set": { "is_enabled": enabled } },
            )
            .await?;
        Ok(())
    }

    pub async fn set_helper_last_error(&self, user_id: i64, err: Option<&str>) -> Result<()> {
        let update = match err {
            Some(msg) => doc! { "$set": { "last_error": msg } },
            None => doc! { "$unset": { "last_error": "" } },
        };
        self.helpers.update_one(doc! { "_id": user_id }, update).await?;
        Ok(())
    }

    pub async fn delete_helper(&self, user_id: i64) -> Result<()> {
        self.helpers.delete_one(doc! { "_id": user_id }).await?;
        Ok(())
    }

    pub async fn is_helper_failover_active(&self) -> Result<bool> {
        let Some(d) = self
            .settings
            .find_one(doc! { "_id": "helper_settings" })
            .await?
        else {
            return Ok(true);
        };
        Ok(d.get_bool("auto_failover").unwrap_or(true))
    }

    pub async fn set_helper_failover_active(&self, active: bool) -> Result<()> {
        self.settings
            .update_one(
                doc! { "_id": "helper_settings" },
                doc! { "$set": { "auto_failover": active } },
            )
            .upsert(true)
            .await?;
        Ok(())
    }
}

fn parse_helper_doc(d: &Document) -> Option<HelperAccountDoc> {
    let user_id = bson_to_i64(d.get("_id"))?;
    Some(HelperAccountDoc {
        user_id,
        first_name: d.get_str("first_name").unwrap_or("").to_string(),
        username: d
            .get_str("username")
            .ok()
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        phone_masked: d
            .get_str("phone_masked")
            .ok()
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        session_file: d.get_str("session_file").unwrap_or("").to_string(),
        session_string: d
            .get_str("session_string")
            .ok()
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        is_primary: d.get_bool("is_primary").unwrap_or(false),
        is_enabled: d.get_bool("is_enabled").unwrap_or(true),
        added_by: bson_to_i64(d.get("added_by")).unwrap_or(0),
        added_at: bson_to_i64(d.get("added_at")).unwrap_or(0),
        last_error: d
            .get_str("last_error")
            .ok()
            .filter(|s| !s.is_empty())
            .map(str::to_string),
    })
}

fn bson_to_i64(b: Option<&Bson>) -> Option<i64> {
    match b {
        Some(Bson::Int64(v)) => Some(*v),
        Some(Bson::Int32(v)) => Some(*v as i64),
        Some(Bson::Double(v)) => Some(*v as i64),
        _ => None,
    }
}

fn extract_i64_array(b: Option<&Bson>) -> Vec<i64> {
    let Some(Bson::Array(arr)) = b else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|item| bson_to_i64(Some(item)))
        .collect()
}

fn parse_group_doc(d: &Document) -> GroupDoc {
    let id = bson_to_i64(d.get("_id")).unwrap_or(0);
    let title = d.get_str("title").unwrap_or("").to_string();
    let queue_mode = d.get_bool("queue_mode").unwrap_or(false);
    let player_admins = extract_i64_array(d.get("player_admins"));
    let player_vices = extract_i64_array(d.get("player_vices"));

    let preferred_helper_id = bson_to_i64(d.get("preferred_helper_id"));

    let mut queue = Vec::new();
    if let Some(Bson::Array(arr)) = d.get("queue") {
        for item in arr {
            if let Ok(q) = bson::from_bson::<QueueItem>(item.clone()) {
                queue.push(q);
            }
        }
    }

    let mut voice_stats = HashMap::new();
    if let Some(Bson::Document(vs)) = d.get("voice_stats") {
        for (k, v) in vs {
            if let Some(n) = bson_to_i64(Some(v)) {
                voice_stats.insert(k.clone(), n);
            }
        }
    }

    GroupDoc {
        id,
        title,
        queue_mode,
        queue,
        player_admins,
        player_vices,
        preferred_helper_id,
        voice_stats,
    }
}
