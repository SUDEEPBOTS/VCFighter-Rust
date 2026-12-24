//! Shared application state passed across bot handlers, voice engine, and health server.

use crate::config::{AppConfig, Perm};
use crate::db::Db;
use crate::userbot::AssistantPool;
use crate::voice::VoiceEngine;
use std::time::Instant;

pub struct AppState {
    pub cfg: AppConfig,
    pub db: Db,
    pub pool: AssistantPool,
    pub voice: VoiceEngine,
    pub started_at: Instant,
}

impl AppState {
    pub async fn is_owner(&self, user_id: i64) -> bool {
        user_id == self.cfg.owner_id
    }

    pub async fn has_perm(&self, user_id: i64, perm: Perm) -> bool {
        if user_id == self.cfg.owner_id {
            return true;
        }
        if !self.db.is_sudo(user_id).await {
            return false;
        }
        self.db.sudo_perms().await.allows(perm)
    }
}
