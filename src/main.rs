//! VCFighter-Rust entrypoint — native Telegram multi-client Voice Chat & Audio DSP engine.

mod bot_api;
mod config;
mod db;
mod dsp;
mod handlers;
mod session;
mod state;
mod tgtools;
mod ui;
mod userbot;
mod voice;
mod web;

use crate::bot_api::BotApi;
use crate::config::AppConfig;
use crate::db::Db;
use crate::state::AppState;
use crate::userbot::AssistantPool;
use crate::voice::VoiceEngine;
use anyhow::Result;
use std::sync::Arc;
use std::time::Instant;
use tracing::{info, warn};
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<()> {
    let _ = dotenvy::dotenv();
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let cfg = AppConfig::from_env()?;
    info!("Starting {} v{} (Rust)...", cfg.bot_name, cfg.bot_version);

    let db = Db::connect(&cfg).await?;
    let pool = AssistantPool::new();

    // Load sessions from MongoDB first, falling back to STARTUP_SESSIONS env var.
    let mut sessions = db.get_active_sessions().await.unwrap_or_default();
    if sessions.is_empty() && !cfg.startup_sessions.is_empty() {
        sessions = cfg.startup_sessions.clone();
    }
    if !sessions.is_empty() {
        pool.connect_all(&sessions, cfg.api_id, &cfg.api_hash).await;
    } else {
        warn!("No assistant sessions configured — voice features stay standby until added");
    }

    let voice = VoiceEngine::new(db.clone(), pool.clone());
    let tgtools = tgtools::TgToolsClient::new(std::env::var("TGTOOLS_API_URL").ok());
    let state = Arc::new(AppState {
        cfg: cfg.clone(),
        db,
        pool,
        voice,
        tgtools,
        started_at: Instant::now(),
    });

    // Spawn lightweight Axum health server.
    let web_state = Arc::clone(&state);
    let port = cfg.port;
    tokio::spawn(async move {
        if let Err(e) = web::serve(web_state, port).await {
            warn!("Health server stopped: {e}");
        }
    });

    // Periodic cleanup of expired recordings.
    let cleanup_state = Arc::clone(&state);
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(900));
        loop {
            interval.tick().await;
            let removed = cleanup_state
                .db
                .cleanup_old_recordings(cleanup_state.cfg.max_recording_age_sec)
                .await;
            if removed > 0 {
                info!("Cleaned {removed} expired recording entries");
            }
        }
    });

    // Connect bot client over native Ferogram MTProto with burst-safe update queue.
    let backend = Arc::new(ferogram::InMemoryBackend::new());
    let (client, shutdown) = ferogram::Client::builder()
        .api_id(cfg.api_id)
        .api_hash(&cfg.api_hash)
        .session_backend(backend)
        .update_queue_capacity(4096)
        .connect()
        .await
        .map_err(|e| anyhow::anyhow!("ferogram bot connect failed: {e}"))?;

    if !client.is_authorized().await.unwrap_or(false) {
        client
            .bot_sign_in(&cfg.bot_token)
            .await
            .map_err(|e| anyhow::anyhow!("ferogram bot_sign_in failed: {e}"))?;
    }

    let me = client.get_me().await?;
    info!(
        "Bot online via Ferogram MTProto as @{} (id={})",
        me.username.clone().unwrap_or_default(),
        me.id
    );

    let bot_client = Arc::new(client);
    let bot_api = BotApi::new(&cfg.bot_token);
    let mut stream = bot_client.stream_updates();

    let ctrl_c = tokio::signal::ctrl_c();
    tokio::pin!(ctrl_c);

    loop {
        tokio::select! {
            _ = &mut ctrl_c => {
                info!("Shutdown signal received — stopping assistants and bot cleanly");
                state.pool.shutdown_all();
                shutdown.cancel();
                break;
            }
            maybe_upd = stream.next() => {
                let Some(upd) = maybe_upd else {
                    info!("Bot update stream ended");
                    break;
                };
                match upd {
                    ferogram::Update::NewMessage(raw_msg) => {
                        let bc = Arc::clone(&bot_client);
                        let api = bot_api.clone();
                        let st = Arc::clone(&state);
                        tokio::spawn(async move {
                            handlers::handle_new_message(bc, api, st, raw_msg).await;
                        });
                    }
                    ferogram::Update::CallbackQuery(cq) => {
                        let Some(peer) = cq.chat_peer.as_ref() else { continue };
                        let Some(mid) = cq.message_id else { continue };
                        let chat_id = handlers::peer_to_bot_api_id(peer);
                        let data = cq
                            .data_raw
                            .as_deref()
                            .and_then(|b| std::str::from_utf8(b).ok())
                            .unwrap_or("")
                            .to_string();
                        let bc = Arc::clone(&bot_client);
                        let api = bot_api.clone();
                        let st = Arc::clone(&state);
                        let qid = cq.query_id;
                        let uid = cq.user_id;
                        tokio::spawn(async move {
                            handlers::handle_callback(bc, api, st, qid, chat_id, mid, uid, data).await;
                        });
                    }
                    _ => {}
                }
            }
        }
    }

    Ok(())
}
