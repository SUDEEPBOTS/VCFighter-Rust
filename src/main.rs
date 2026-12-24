//! VCFighter-Rust entrypoint — native Telegram multi-client Voice Chat & Audio DSP engine.

mod bot_api;
mod config;
mod db;
mod dsp;
mod handlers;
mod login;
mod session;
mod state;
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
use ferogram::SessionBackend;
use ferogram_session::PersistedSession;
use std::sync::Arc;
use std::time::{Duration, Instant};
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
    let state = Arc::new(AppState {
        cfg: cfg.clone(),
        db: db.clone(),
        pool,
        voice,
        started_at: Instant::now(),
    });

    // Spawn lightweight Axum health server BEFORE bot MTProto sign-in so
    // `/health` stays alive even during Telegram FLOOD_WAIT backoff.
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
        let mut interval = tokio::time::interval(Duration::from_secs(900));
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

    // Restore persisted bot MTProto session from MongoDB to avoid FLOOD_WAIT on restarts.
    let bot_id_key = cfg
        .bot_token
        .split(':')
        .next()
        .unwrap_or("default")
        .to_string();
    let backend = Arc::new(ferogram::InMemoryBackend::new());
    if let Some(bytes) = db.load_bot_session(&bot_id_key).await {
        if let Ok(sess) = PersistedSession::from_bytes(&bytes) {
            let _ = backend.save(&sess);
            info!("Loaded persisted bot MTProto session from MongoDB (bot_id={bot_id_key})");
        }
    }

    let (client, shutdown) = ferogram::Client::builder()
        .api_id(cfg.api_id)
        .api_hash(&cfg.api_hash)
        .session_backend(Arc::clone(&backend) as Arc<dyn SessionBackend>)
        .update_queue_capacity(4096)
        .connect()
        .await
        .map_err(|e| anyhow::anyhow!("ferogram bot connect failed: {e}"))?;

    // Sign in only if no valid persisted session was loaded.
    // On FLOOD_WAIT, sleep cleanly instead of crash-looping into a longer wait.
    loop {
        if client.is_authorized().await.unwrap_or(false) {
            break;
        }
        match client.bot_sign_in(&cfg.bot_token).await {
            Ok(_) => {
                if let Err(e) = client.save_session().await {
                    warn!("bot save_session warning: {e}");
                }
                if let Ok(Some(sess)) = backend.load() {
                    db.save_bot_session(&bot_id_key, sess.to_bytes()).await;
                    info!("Persisted bot MTProto session to MongoDB (bot_id={bot_id_key})");
                }
                break;
            }
            Err(e) => {
                let msg = e.to_string();
                if let Some(wait_sec) = parse_flood_wait(&msg) {
                    let sleep_s = wait_sec.saturating_add(5);
                    warn!("Bot sign-in FLOOD_WAIT ({wait_sec}s) — sleeping {sleep_s}s cleanly before retry");
                    tokio::time::sleep(Duration::from_secs(sleep_s)).await;
                    continue;
                }
                return Err(anyhow::anyhow!("ferogram bot_sign_in failed: {msg}"));
            }
        }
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

    let shutdown_sig = async {
        #[cfg(unix)]
        {
            if let Ok(mut sigterm) =
                tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            {
                tokio::select! {
                    _ = tokio::signal::ctrl_c() => {}
                    _ = sigterm.recv() => {}
                }
            } else {
                let _ = tokio::signal::ctrl_c().await;
            }
        }
        #[cfg(not(unix))]
        {
            let _ = tokio::signal::ctrl_c().await;
        }
    };
    tokio::pin!(shutdown_sig);

    loop {
        tokio::select! {
            _ = &mut shutdown_sig => {
                info!("Shutdown signal received — saving bot session and stopping cleanly");
                let _ = bot_client.save_session().await;
                if let Ok(Some(sess)) = backend.load() {
                    db.save_bot_session(&bot_id_key, sess.to_bytes()).await;
                }
                state.pool.shutdown_all();
                shutdown.cancel();
                break;
            }
            maybe_upd = stream.next() => {
                let Some(upd) = maybe_upd else {
                    info!("Bot update stream ended");
                    let _ = bot_client.save_session().await;
                    if let Ok(Some(sess)) = backend.load() {
                        db.save_bot_session(&bot_id_key, sess.to_bytes()).await;
                    }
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

fn parse_flood_wait(msg: &str) -> Option<u64> {
    if !msg.to_ascii_uppercase().contains("FLOOD_WAIT") {
        return None;
    }
    let digits: String = msg
        .split("value:")
        .nth(1)
        .unwrap_or(msg)
        .chars()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(|c| c.is_ascii_digit())
        .collect();
    digits.parse().ok().or(Some(60))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_flood_wait_seconds() {
        assert_eq!(
            parse_flood_wait("RPC 420: FLOOD_WAIT (value: 698)"),
            Some(698)
        );
        assert_eq!(parse_flood_wait("unrelated error"), None);
    }
}
