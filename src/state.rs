//! Shared application state passed across bot handlers, voice engine, and health server.

use crate::config::AppConfig;
use crate::db::Db;
use crate::tgtools::TgToolsClient;
use crate::userbot::AssistantPool;
use crate::voice::VoiceEngine;
use std::time::Instant;

pub struct AppState {
    pub cfg: AppConfig,
    pub db: Db,
    pub pool: AssistantPool,
    pub voice: VoiceEngine,
    pub tgtools: TgToolsClient,
    pub started_at: Instant,
}

impl AppState {
    pub async fn is_owner(&self, user_id: i64) -> bool {
        user_id == self.cfg.owner_id
    }

    pub async fn is_authorized(&self, user_id: i64) -> bool {
        user_id == self.cfg.owner_id || self.db.is_sudo(user_id).await
    }
}
