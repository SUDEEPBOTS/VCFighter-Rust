//! Multi-assistant Ferogram MTProto pool with DC fast-flow selection,
//! hot add/remove, burst-safe update drain (`update_queue_capacity(2048)`),
//! and live RTT telemetry.

use crate::session::{decode_pyrogram_session, default_dc_addr, DecodedSession};
use dashmap::DashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tracing::{info, warn};

const DC5_ENDPOINTS: &[&str] = &[
    "91.108.56.100:443",
    "91.108.56.101:443",
    "91.108.56.130:443",
    "91.108.56.164:443",
    "91.108.56.165:443",
    "91.108.56.180:443",
];

pub struct AssistantInfo {
    pub index: usize,
    pub dc_id: u8,
    pub addr: String,
    pub session_string: String,
    pub user_id: AtomicU64,
    pub healthy: AtomicBool,
    pub rtt_ms: AtomicU64,
}

#[derive(Clone)]
pub struct AssistantPool {
    next_index: Arc<AtomicUsize>,
    infos: Arc<DashMap<usize, Arc<AssistantInfo>>>,
    clients: Arc<DashMap<usize, ferogram::Client>>,
    shutdowns: Arc<DashMap<usize, ferogram::ShutdownToken>>,
}

impl AssistantPool {
    pub fn new() -> Self {
        Self {
            next_index: Arc::new(AtomicUsize::new(1)),
            infos: Arc::new(DashMap::new()),
            clients: Arc::new(DashMap::new()),
            shutdowns: Arc::new(DashMap::new()),
        }
    }

    pub async fn connect_all(
        &self,
        sessions: &[String],
        api_id: i32,
        api_hash: &str,
    ) -> usize {
        let mut connected = 0usize;
        for sess_str in sessions {
            if self.add_session(sess_str, api_id, api_hash).await.is_ok() {
                connected += 1;
            }
        }
        info!("Assistant pool ready: {connected}/{} connected", sessions.len());
        connected
    }

    /// Decode, connect, verify with `get_me()`, and register a new assistant session at runtime.
    pub async fn add_session(
        &self,
        session_str: &str,
        api_id: i32,
        api_hash: &str,
    ) -> anyhow::Result<(usize, u64, u8, u64)> {
        let decoded = decode_pyrogram_session(session_str)?;
        // Prevent duplicate user_id connections.
        for e in self.infos.iter() {
            if e.user_id.load(Ordering::Relaxed) == decoded.user_id && decoded.user_id != 0 {
                return Err(anyhow::anyhow!(
                    "Assistant user_id {} is already connected as #{}",
                    decoded.user_id,
                    e.index
                ));
            }
        }
        let idx = self.next_index.fetch_add(1, Ordering::Relaxed);
        match self
            .connect_one(idx, session_str.trim(), decoded, api_id, api_hash)
            .await
        {
            Some((uid, dc_id, rtt)) => Ok((idx, uid, dc_id, rtt)),
            None => Err(anyhow::anyhow!("Failed to connect/authorize assistant session")),
        }
    }

    /// Disconnect and remove an assistant by its pool index, returning its session string if present.
    pub fn remove_index(&self, index: usize) -> Option<String> {
        if let Some((_, sh)) = self.shutdowns.remove(&index) {
            sh.cancel();
        }
        self.clients.remove(&index);
        self.infos.remove(&index).map(|(_, info)| info.session_string.clone())
    }

    /// Gracefully call MTProto `auth.LogOut`, disconnect, and remove an assistant session.
    pub async fn logout_index(&self, index: usize) -> Option<String> {
        if let Some(client) = self.client(index) {
            let _ = tokio::time::timeout(
                Duration::from_secs(5),
                client.invoke(&ferogram_tl_types::functions::auth::LogOut {}),
            )
            .await;
        }
        self.remove_index(index)
    }

    /// Return `(index, user_id, dc_id, rtt_ms, healthy)` sorted by pool index.
    pub fn list_summary(&self) -> Vec<(usize, u64, u8, u64, bool)> {
        let mut out: Vec<(usize, u64, u8, u64, bool)> = self
            .infos
            .iter()
            .map(|e| {
                let i = e.value();
                (
                    i.index,
                    i.user_id.load(Ordering::Relaxed),
                    i.dc_id,
                    i.rtt_ms.load(Ordering::Relaxed),
                    i.healthy.load(Ordering::Relaxed),
                )
            })
            .collect();
        out.sort_by_key(|t| t.0);
        out
    }

    async fn connect_one(
        &self,
        index: usize,
        session_string: &str,
        decoded: DecodedSession,
        api_id: i32,
        api_hash: &str,
    ) -> Option<(u64, u8, u64)> {
        let effective_api_id = if decoded.api_id > 0 {
            decoded.api_id as i32
        } else {
            api_id
        };
        let addrs: Vec<&str> = if !decoded.test_mode && decoded.dc_id == 5 {
            DC5_ENDPOINTS.to_vec()
        } else {
            vec![default_dc_addr(decoded.dc_id)]
        };

        for (attempt, addr) in addrs.iter().enumerate() {
            let persisted = ferogram_session::PersistedSession {
                home_dc_id: decoded.dc_id as i32,
                dcs: vec![ferogram::DcEntry {
                    dc_id: decoded.dc_id as i32,
                    addr: (*addr).to_string(),
                    auth_key: Some(decoded.auth_key),
                    first_salt: 0,
                    time_offset: 0,
                    flags: ferogram::DcFlags::NONE,
                }],
                ..Default::default()
            };
            let backend = Arc::new(ferogram::InMemoryBackend::new());
            let _ = ferogram::SessionBackend::save(backend.as_ref(), &persisted);

            let fut = ferogram::Client::builder()
                .api_id(effective_api_id)
                .api_hash(api_hash)
                .session_backend(backend)
                // Large enough to absorb single-tick bursts before drain task runs.
                .update_queue_capacity(2048)
                .connect();

            let Ok(Ok((client, shutdown))) =
                tokio::time::timeout(Duration::from_secs(20), fut).await
            else {
                continue;
            };

            let t0 = Instant::now();
            let ping_ok = matches!(
                tokio::time::timeout(
                    Duration::from_secs(2),
                    client.invoke(&ferogram_tl_types::functions::Ping {
                        ping_id: (attempt + 1) as i64,
                    }),
                )
                .await,
                Ok(Ok(_))
            );
            let rtt = t0.elapsed().as_millis() as u64;
            if decoded.dc_id == 5 && ping_ok && rtt > 50 && attempt + 1 < addrs.len() {
                info!("Assistant #{index} high RTT ({rtt}ms via {addr}), retrying next DC5 endpoint");
                shutdown.cancel();
                continue;
            }

            let Ok(Ok(me)) = tokio::time::timeout(Duration::from_secs(12), client.get_me()).await
            else {
                warn!("Assistant #{index} failed get_me() — session may be revoked");
                shutdown.cancel();
                return None;
            };

            let drain_client = client.clone();
            tokio::spawn(async move {
                let mut stream = drain_client.stream_updates();
                while stream.next().await.is_some() {}
            });

            let uid = me.id.max(0) as u64;
            let info = Arc::new(AssistantInfo {
                index,
                dc_id: decoded.dc_id,
                addr: (*addr).to_string(),
                session_string: session_string.to_string(),
                user_id: AtomicU64::new(uid),
                healthy: AtomicBool::new(true),
                rtt_ms: AtomicU64::new(rtt),
            });
            self.infos.insert(index, info);
            self.clients.insert(index, client);
            self.shutdowns.insert(index, shutdown);
            info!(
                "Assistant #{index} online (DC {}, id={}, rtt={}ms via {})",
                decoded.dc_id, uid, rtt, addr
            );
            return Some((uid, decoded.dc_id, rtt));
        }
        None
    }

    pub fn client(&self, index: usize) -> Option<ferogram::Client> {
        self.clients.get(&index).map(|c| c.clone())
    }

    pub fn all_indices(&self) -> Vec<usize> {
        let mut ids: Vec<usize> = self.clients.iter().map(|e| *e.key()).collect();
        ids.sort_unstable();
        ids
    }

    pub fn online_count(&self) -> usize {
        self.infos
            .iter()
            .filter(|e| e.healthy.load(Ordering::Relaxed))
            .count()
    }

    pub async fn status_lines(&self) -> Vec<String> {
        let mut keys: Vec<usize> = self.infos.iter().map(|e| *e.key()).collect();
        keys.sort_unstable();
        let mut out = Vec::with_capacity(keys.len());
        for k in keys {
            if let Some(info) = self.infos.get(&k) {
                let ok = info.healthy.load(Ordering::Relaxed);
                let uid = info.user_id.load(Ordering::Relaxed);
                let mut rtt = info.rtt_ms.load(Ordering::Relaxed);
                if let Some(c) = self.client(k) {
                    let t0 = Instant::now();
                    if matches!(
                        tokio::time::timeout(
                            Duration::from_secs(2),
                            c.invoke(&ferogram_tl_types::functions::Ping { ping_id: k as i64 }),
                        )
                        .await,
                        Ok(Ok(_))
                    ) {
                        rtt = t0.elapsed().as_millis() as u64;
                        info.rtt_ms.store(rtt, Ordering::Relaxed);
                    }
                }
                let badge = if ok { "ONLINE" } else { "OFFLINE" };
                out.push(format!(
                    "▸ <b>#{}</b> <code>{badge}</code> · DC{} · id <code>{uid}</code> · <code>{rtt} ms</code>",
                    info.index, info.dc_id
                ));
            }
        }
        out
    }

    pub fn shutdown_all(&self) {
        for e in self.shutdowns.iter() {
            e.value().cancel();
        }
    }
}
