//! MongoDB persistence layer with zero-latency in-memory caches.
//!
//! Collections: `settings`, `dsp`, `userbots`, `targets`, `sudo`, `recordings`, `access_hashes`.

use crate::config::{
    AppConfig, CallSettings, DspSettings, EmojiMode, FxMode, PitchMode, StreamMode, SudoPerms,
};
use anyhow::{anyhow, Result};
use dashmap::DashMap;
use futures::TryStreamExt;
use mongodb::bson::{doc, Document};
use mongodb::options::UpdateOptions;
use mongodb::{Client, Database as MongoDb};
use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::RwLock;
use tracing::info;

#[derive(Debug, Clone)]
pub struct UserbotRecord {
    pub session_string: String,
    pub phone: String,
    pub added_by: i64,
    pub added_at: i64,
    pub active: bool,
}

#[derive(Debug, Clone)]
pub struct TargetRecord {
    pub chat_id: i64,
    pub invite_link: String,
    pub userbots_joined: Vec<String>,
    pub added_at: i64,
}

#[derive(Debug, Clone)]
pub struct SudoRecord {
    pub user_id: i64,
    pub added_by: i64,
    pub added_at: i64,
}

#[derive(Debug, Clone)]
pub struct GlobalSettings {
    pub mode: StreamMode,
    pub emoji_mode: EmojiMode,
    pub logger_chat: i64,
    pub call: CallSettings,
    pub sudo_perms: SudoPerms,
}

#[derive(Clone)]
pub struct Db {
    inner: MongoDb,
    settings_cache: Arc<RwLock<GlobalSettings>>,
    dsp_cache: Arc<RwLock<DspSettings>>,
    sudo_cache: Arc<RwLock<HashSet<i64>>>,
    access_hashes: Arc<DashMap<i64, i64>>,
}

impl Db {
    pub async fn connect(cfg: &AppConfig) -> Result<Self> {
        let client = Client::with_uri_str(&cfg.mongo_uri)
            .await
            .map_err(|e| anyhow!("MongoDB connect failed: {e}"))?;
        let inner = client.database(&cfg.db_name);
        inner
            .run_command(doc! { "ping": 1 })
            .await
            .map_err(|e| anyhow!("MongoDB ping failed: {e}"))?;
        info!("Connected to MongoDB database `{}`", cfg.db_name);

        let initial_settings = GlobalSettings {
            mode: cfg.default_mode,
            emoji_mode: cfg.default_emoji_mode,
            logger_chat: cfg.log_channel,
            call: cfg.default_call.clone(),
            sudo_perms: SudoPerms::default(),
        };
        let db = Self {
            inner,
            settings_cache: Arc::new(RwLock::new(initial_settings)),
            dsp_cache: Arc::new(RwLock::new(cfg.default_dsp.clone())),
            sudo_cache: Arc::new(RwLock::new(cfg.sudo_users.iter().copied().collect())),
            access_hashes: Arc::new(DashMap::new()),
        };
        db.hydrate(cfg).await?;
        Ok(db)
    }

    async fn hydrate(&self, cfg: &AppConfig) -> Result<()> {
        // Settings
        if let Some(doc) = self
            .inner
            .collection::<Document>("settings")
            .find_one(doc! { "_id": "global" })
            .await?
        {
            let mut s = self.settings_cache.write().await;
            if let Ok(m) = doc.get_str("mode") {
                s.mode = StreamMode::parse(m);
            }
            if let Ok(em) = doc.get_str("emoji_mode") {
                s.emoji_mode = EmojiMode::parse(em);
            }
            if let Ok(lc) = doc.get_i64("logger_chat") {
                s.logger_chat = lc;
            }
            if let Ok(c) = doc.get_document("call") {
                if let Ok(st) = c.get_str("stream_type") {
                    s.call.stream_type = st.to_string();
                }
                if let Ok(q) = c.get_str("quality") {
                    s.call.quality = q.to_string();
                }
                if let Ok(ns) = c.get_bool("noise_suppression") {
                    s.call.noise_suppression = ns;
                }
                if let Ok(lp) = c.get_bool("loop_enabled") {
                    s.call.loop_enabled = lp;
                }
            }
            if let Ok(sp) = doc.get_document("sudo_perms") {
                if let Ok(v) = sp.get_bool("voice") {
                    s.sudo_perms.voice = v;
                }
                if let Ok(v) = sp.get_bool("dsp") {
                    s.sudo_perms.dsp = v;
                }
                if let Ok(v) = sp.get_bool("settings") {
                    s.sudo_perms.settings = v;
                }
                if let Ok(v) = sp.get_bool("targets") {
                    s.sudo_perms.targets = v;
                }
                if let Ok(v) = sp.get_bool("connect") {
                    s.sudo_perms.connect = v;
                }
            }
        } else {
            let s = self.settings_cache.read().await.clone();
            self.persist_settings(&s).await?;
        }

        // DSP
        if let Some(doc) = self
            .inner
            .collection::<Document>("dsp")
            .find_one(doc! { "_id": "global" })
            .await?
        {
            let mut d = self.dsp_cache.write().await;
            if let Ok(v) = doc.get_f64("volume") {
                d.volume = (v as f32).clamp(0.1, 100.0);
            }
            if let Ok(b) = doc.get_bool("compressor") {
                d.compressor = b;
            }
            if let Ok(b) = doc.get_bool("limiter") {
                d.limiter = b;
            }
            if let Ok(bass) = doc.get_i32("bass") {
                d.bass = bass.clamp(0, 40);
            }
            if let Ok(p) = doc.get_str("pitch") {
                d.pitch = PitchMode::parse(p);
            }
            if let Ok(b) = doc.get_bool("echo") {
                d.echo = b;
            }
            if let Ok(fx) = doc.get_str("fx") {
                if let Some(m) = FxMode::parse(fx) {
                    d.fx = m;
                }
            }
        } else {
            let d = self.dsp_cache.read().await.clone();
            self.persist_dsp(&d).await?;
        }

        // Sudo users
        let mut cursor = self.inner.collection::<Document>("sudo").find(doc! {}).await?;
        let mut sudos: HashSet<i64> = cfg.sudo_users.iter().copied().collect();
        while let Some(doc) = cursor.try_next().await? {
            if let Ok(uid) = doc.get_i64("user_id") {
                sudos.insert(uid);
            }
        }
        let sudo_count = sudos.len();
        *self.sudo_cache.write().await = sudos;

        // Channel access hashes
        let mut hcur = self
            .inner
            .collection::<Document>("access_hashes")
            .find(doc! {})
            .await?;
        let mut hash_count = 0usize;
        while let Some(doc) = hcur.try_next().await? {
            if let (Ok(cid), Ok(ah)) = (doc.get_i64("channel_id"), doc.get_i64("access_hash")) {
                self.access_hashes.insert(cid, ah);
                hash_count += 1;
            }
        }

        info!("DB caches hydrated: {sudo_count} sudoers, {hash_count} access_hashes");
        Ok(())
    }

    pub async fn ping_ms(&self) -> u128 {
        let t0 = Instant::now();
        let _ = self.inner.run_command(doc! { "ping": 1 }).await;
        t0.elapsed().as_millis()
    }

    // ── Settings ──────────────────────────────────────────────────

    pub async fn settings(&self) -> GlobalSettings {
        self.settings_cache.read().await.clone()
    }

    async fn persist_settings(&self, s: &GlobalSettings) -> Result<()> {
        self.inner
            .collection::<Document>("settings")
            .update_one(
                doc! { "_id": "global" },
                doc! { "$set": {
                    "mode": s.mode.as_str(),
                    "emoji_mode": s.emoji_mode.as_str(),
                    "logger_chat": s.logger_chat,
                    "call": {
                        "stream_type": &s.call.stream_type,
                        "quality": &s.call.quality,
                        "noise_suppression": s.call.noise_suppression,
                        "loop_enabled": s.call.loop_enabled,
                    },
                    "sudo_perms": {
                        "voice": s.sudo_perms.voice,
                        "dsp": s.sudo_perms.dsp,
                        "settings": s.sudo_perms.settings,
                        "targets": s.sudo_perms.targets,
                        "connect": s.sudo_perms.connect,
                    }
                }},
            )
            .with_options(UpdateOptions::builder().upsert(true).build())
            .await?;
        Ok(())
    }

    pub async fn set_mode(&self, mode: StreamMode) -> Result<()> {
        let snapshot = {
            let mut s = self.settings_cache.write().await;
            s.mode = mode;
            s.clone()
        };
        self.persist_settings(&snapshot).await
    }

    pub async fn set_emoji_mode(&self, mode: EmojiMode) -> Result<()> {
        let snapshot = {
            let mut s = self.settings_cache.write().await;
            s.emoji_mode = mode;
            s.clone()
        };
        self.persist_settings(&snapshot).await
    }

    pub async fn update_sudo_perms<F: FnOnce(&mut SudoPerms)>(&self, f: F) -> Result<SudoPerms> {
        let snapshot = {
            let mut s = self.settings_cache.write().await;
            f(&mut s.sudo_perms);
            s.clone()
        };
        self.persist_settings(&snapshot).await?;
        Ok(snapshot.sudo_perms)
    }

    pub async fn sudo_perms(&self) -> SudoPerms {
        self.settings_cache.read().await.sudo_perms.clone()
    }

    pub async fn update_call<F: FnOnce(&mut CallSettings)>(&self, f: F) -> Result<CallSettings> {
        let snapshot = {
            let mut s = self.settings_cache.write().await;
            f(&mut s.call);
            s.clone()
        };
        self.persist_settings(&snapshot).await?;
        Ok(snapshot.call)
    }

    // ── DSP ───────────────────────────────────────────────────────

    pub async fn dsp(&self) -> DspSettings {
        self.dsp_cache.read().await.clone()
    }

    async fn persist_dsp(&self, d: &DspSettings) -> Result<()> {
        self.inner
            .collection::<Document>("dsp")
            .update_one(
                doc! { "_id": "global" },
                doc! { "$set": {
                    "volume": d.volume as f64,
                    "compressor": d.compressor,
                    "limiter": d.limiter,
                    "bass": d.bass,
                    "pitch": d.pitch.as_str(),
                    "echo": d.echo,
                    "fx": d.fx.as_str(),
                }},
            )
            .with_options(UpdateOptions::builder().upsert(true).build())
            .await?;
        Ok(())
    }

    pub async fn update_dsp<F: FnOnce(&mut DspSettings)>(&self, f: F) -> Result<DspSettings> {
        let snapshot = {
            let mut d = self.dsp_cache.write().await;
            f(&mut d);
            d.volume = d.volume.clamp(0.1, 100.0);
            d.bass = d.bass.clamp(0, 40);
            d.clone()
        };
        self.persist_dsp(&snapshot).await?;
        Ok(snapshot)
    }

    pub async fn reset_dsp(&self) -> Result<DspSettings> {
        let d = DspSettings::default();
        *self.dsp_cache.write().await = d.clone();
        self.persist_dsp(&d).await?;
        Ok(d)
    }

    // ── Sudo ──────────────────────────────────────────────────────

    pub async fn is_sudo(&self, user_id: i64) -> bool {
        self.sudo_cache.read().await.contains(&user_id)
    }

    pub async fn sudo_list(&self) -> Vec<i64> {
        let mut v: Vec<i64> = self.sudo_cache.read().await.iter().copied().collect();
        v.sort_unstable();
        v
    }

    pub async fn add_sudo(&self, user_id: i64, added_by: i64) -> Result<()> {
        let now = unix_now();
        self.inner
            .collection::<Document>("sudo")
            .update_one(
                doc! { "user_id": user_id },
                doc! { "$set": { "user_id": user_id, "added_by": added_by, "added_at": now } },
            )
            .with_options(UpdateOptions::builder().upsert(true).build())
            .await?;
        self.sudo_cache.write().await.insert(user_id);
        Ok(())
    }

    pub async fn remove_sudo(&self, user_id: i64) -> Result<()> {
        self.inner
            .collection::<Document>("sudo")
            .delete_one(doc! { "user_id": user_id })
            .await?;
        self.sudo_cache.write().await.remove(&user_id);
        Ok(())
    }

    // ── Userbots ──────────────────────────────────────────────────

    pub async fn get_active_sessions(&self) -> Result<Vec<String>> {
        let mut cur = self
            .inner
            .collection::<Document>("userbots")
            .find(doc! { "active": true })
            .await?;
        let mut out = Vec::new();
        while let Some(doc) = cur.try_next().await? {
            if let Ok(s) = doc.get_str("session_string") {
                if !s.trim().is_empty() {
                    out.push(s.to_string());
                }
            }
        }
        Ok(out)
    }

    pub async fn save_userbot(&self, rec: &UserbotRecord) -> Result<()> {
        self.inner
            .collection::<Document>("userbots")
            .update_one(
                doc! { "session_string": &rec.session_string },
                doc! { "$set": {
                    "session_string": &rec.session_string,
                    "phone": &rec.phone,
                    "added_by": rec.added_by,
                    "added_at": rec.added_at,
                    "active": rec.active,
                }},
            )
            .with_options(UpdateOptions::builder().upsert(true).build())
            .await?;
        Ok(())
    }

    pub async fn delete_userbot_by_session(&self, session_string: &str) -> Result<bool> {
        let res = self
            .inner
            .collection::<Document>("userbots")
            .delete_one(doc! { "session_string": session_string })
            .await?;
        Ok(res.deleted_count > 0)
    }

    // ── Targets ───────────────────────────────────────────────────

    pub async fn upsert_target(&self, chat_id: i64, invite_link: &str) -> Result<()> {
        let now = unix_now();
        self.inner
            .collection::<Document>("targets")
            .update_one(
                doc! { "chat_id": chat_id },
                doc! { "$set": {
                    "chat_id": chat_id,
                    "invite_link": invite_link,
                    "added_at": now,
                }},
            )
            .with_options(UpdateOptions::builder().upsert(true).build())
            .await?;
        Ok(())
    }

    pub async fn primary_target(&self) -> Result<Option<i64>> {
        let mut cur = self
            .inner
            .collection::<Document>("targets")
            .find(doc! {})
            .sort(doc! { "added_at": -1 })
            .limit(1)
            .await?;
        if let Some(doc) = cur.try_next().await? {
            return Ok(doc.get_i64("chat_id").ok());
        }
        Ok(None)
    }

    pub async fn list_targets(&self) -> Vec<i64> {
        let mut out = Vec::new();
        if let Ok(mut cur) = self
            .inner
            .collection::<Document>("targets")
            .find(doc! {})
            .sort(doc! { "added_at": -1 })
            .await
        {
            while let Ok(Some(doc)) = cur.try_next().await {
                if let Ok(cid) = doc.get_i64("chat_id") {
                    out.push(cid);
                }
            }
        }
        out
    }

    pub async fn delete_target(&self, chat_id: i64) -> Result<bool> {
        let res = self
            .inner
            .collection::<Document>("targets")
            .delete_one(doc! { "chat_id": chat_id })
            .await?;
        Ok(res.deleted_count > 0)
    }

    pub async fn target_count(&self) -> usize {
        self.inner
            .collection::<Document>("targets")
            .count_documents(doc! {})
            .await
            .unwrap_or(0) as usize
    }

    // ── Channel Access Hash Cache ─────────────────────────────────

    pub fn cached_access_hash(&self, channel_id: i64) -> Option<i64> {
        self.access_hashes.get(&channel_id).map(|v| *v)
    }

    pub async fn store_access_hash(&self, channel_id: i64, access_hash: i64) {
        self.access_hashes.insert(channel_id, access_hash);
        let _ = self
            .inner
            .collection::<Document>("access_hashes")
            .update_one(
                doc! { "channel_id": channel_id },
                doc! { "$set": { "channel_id": channel_id, "access_hash": access_hash } },
            )
            .with_options(UpdateOptions::builder().upsert(true).build())
            .await;
    }

    // ── Bot MTProto Session Persistence ──────────────────────────

    pub async fn load_bot_session(&self, bot_id: &str) -> Option<Vec<u8>> {
        let doc = self
            .inner
            .collection::<Document>("bot_sessions")
            .find_one(doc! { "_id": bot_id })
            .await
            .ok()??;
        if let Some(mongodb::bson::Bson::Binary(bin)) = doc.get("data") {
            return Some(bin.bytes.clone());
        }
        None
    }

    pub async fn save_bot_session(&self, bot_id: &str, bytes: Vec<u8>) {
        let _ = self
            .inner
            .collection::<Document>("bot_sessions")
            .update_one(
                doc! { "_id": bot_id },
                doc! { "$set": {
                    "data": mongodb::bson::Bson::Binary(mongodb::bson::Binary {
                        subtype: mongodb::bson::spec::BinarySubtype::Generic,
                        bytes,
                    }),
                    "updated_at": unix_now(),
                }},
            )
            .with_options(UpdateOptions::builder().upsert(true).build())
            .await;
    }

    // ── Recordings cleanup ────────────────────────────────────────

    pub async fn cleanup_old_recordings(&self, older_than_sec: i64) -> u64 {
        let cutoff = unix_now() - older_than_sec;
        self.inner
            .collection::<Document>("recordings")
            .delete_many(doc! { "timestamp": { "$lt": cutoff } })
            .await
            .map(|r| r.deleted_count)
            .unwrap_or(0)
    }
}

pub fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}
