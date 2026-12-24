//! Lightweight Axum `/health` and telemetry HTTP server.

use crate::state::AppState;
use axum::{extract::State, routing::get, Json, Router};
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::sync::Arc;
use tracing::info;

pub async fn serve(state: Arc<AppState>, port: u16) -> anyhow::Result<()> {
    let app = Router::new()
        .route("/health", get(health))
        .with_state(state);
    let addr = SocketAddr::from(([0, 0, 0, 0], port));
    info!("Health server listening on http://{addr}/health");
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, app).await?;
    Ok(())
}

async fn health(State(state): State<Arc<AppState>>) -> Json<Value> {
    let settings = state.db.settings().await;
    let dsp = state.db.dsp().await;
    Json(json!({
        "ok": true,
        "service": state.cfg.bot_name,
        "version": state.cfg.bot_version,
        "uptime_sec": state.started_at.elapsed().as_secs(),
        "mode": settings.mode.as_str(),
        "emoji_mode": settings.emoji_mode.as_str(),
        "dsp_profile": dsp.profile_name(),
        "assistants_online": state.pool.online_count(),
        "active_calls": state.voice.active_count(),
    }))
}
