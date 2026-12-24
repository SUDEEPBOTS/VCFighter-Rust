//! Native Telegram Voice Chat engine built on `ntgcalls` (4.0.0-beta07) + `ferogram`.
//!
//! Fixes applied over v0.1.0:
//! - Multi-assistant tracking keyed by `(chat_id, assistant_index)` so every connected
//!   userbot stops/leaves cleanly (no orphaned streams).
//! - Tracks joined WebRTC sessions so `play_file` never double-joins an active call.
//! - Automatic loop replay via `ntgcalls::on_stream_end` broadcast events.
//! - Cleans up generated `*_filtered.ogg` temp files when stopping (never deletes source).

use crate::config::DspSettings;
use crate::db::Db;
use crate::dsp::apply_ffmpeg_filters;
use crate::userbot::AssistantPool;
use anyhow::{anyhow, Result};
use dashmap::DashMap;
use ferogram_tl_types as tl;
use std::path::{Path, PathBuf};
use std::sync::Arc;
#[cfg(feature = "voice-native")]
use tracing::{info, warn};
#[cfg(not(feature = "voice-native"))]
use tracing::warn;

const TELEGRAM_CHANNEL_PREFIX: i64 = 1_000_000_000_000;

#[inline]
pub fn ntg_chat_id(chat_id: i64) -> i64 {
    chat_id
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JoinTarget {
    Invite(String),
    Username(String),
}

/// Parse a public group/channel link (`@user`, `t.me/user`) or private invite link
/// (`https://t.me/+HASH`, `t.me/joinchat/HASH`, `+HASH`).
pub fn parse_join_target(raw: &str) -> Option<JoinTarget> {
    let mut s = raw.trim();
    if s.is_empty() {
        return None;
    }
    // Strip query string / fragment.
    if let Some((head, _)) = s.split_once('?') {
        s = head;
    }
    if let Some((head, _)) = s.split_once('#') {
        s = head;
    }
    s = s.trim_end_matches('/');

    // Strip URL scheme & telegram host prefixes.
    for prefix in [
        "https://telegram.me/",
        "http://telegram.me/",
        "telegram.me/",
        "https://t.me/",
        "http://t.me/",
        "t.me/",
    ] {
        if let Some(rest) = s
            .get(..prefix.len())
            .filter(|p| p.eq_ignore_ascii_case(prefix))
            .map(|_| &s[prefix.len()..])
        {
            s = rest;
            break;
        }
    }

    // Private invite: `+HASH` or `joinchat/HASH`
    if let Some(hash) = s.strip_prefix('+') {
        let h = hash.split('/').next().unwrap_or("").trim();
        if h.len() >= 6 && h.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
            return Some(JoinTarget::Invite(h.to_string()));
        }
        return None;
    }
    if let Some(rest) = s
        .get(..9)
        .filter(|p| p.eq_ignore_ascii_case("joinchat/"))
        .map(|_| &s[9..])
    {
        let h = rest.split('/').next().unwrap_or("").trim();
        if h.len() >= 6 && h.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
            return Some(JoinTarget::Invite(h.to_string()));
        }
        return None;
    }

    // Reject internal `t.me/c/<id>/...` links (no username or invite hash).
    if s.get(..2).is_some_and(|p| p.eq_ignore_ascii_case("c/")) {
        return None;
    }

    // Public username: `@name` or `name` (strip optional trailing `/msg_id`).
    let uname = s
        .trim_start_matches('@')
        .split('/')
        .next()
        .unwrap_or("")
        .trim();
    if uname.len() >= 4
        && uname.len() <= 32
        && uname
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_')
        && uname.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
    {
        return Some(JoinTarget::Username(uname.to_string()));
    }
    None
}

#[derive(Debug, Clone, Default)]
pub struct GcJoinReport {
    pub chat_id: Option<i64>,
    pub title: Option<String>,
    pub joined: usize,
    pub already: usize,
    pub requested: usize,
    pub failed: Vec<String>,
}

#[derive(Clone)]
pub struct ActiveStream {
    pub chat_id: i64,
    pub assistant_index: usize,
    pub source_path: PathBuf,
    pub filtered_path: Option<PathBuf>,
    pub is_video: bool,
    pub loop_enabled: bool,
}

#[derive(Clone)]
pub struct VoiceEngine {
    db: Db,
    pool: AssistantPool,
    /// Keyed by `(chat_id, assistant_index)` for accurate multi-client tracking.
    active: Arc<DashMap<(i64, usize), ActiveStream>>,
    /// Tracks `(chat_id, assistant_index)` where WebRTC join already succeeded.
    joined: Arc<DashMap<(i64, usize), ()>>,
    call_cache: Arc<DashMap<i64, tl::enums::InputGroupCall>>,
    #[cfg(feature = "voice-native")]
    handles: Arc<DashMap<usize, native::NtgHandle>>,
}

impl VoiceEngine {
    pub fn new(db: Db, pool: AssistantPool) -> Self {
        Self {
            db,
            pool,
            active: Arc::new(DashMap::new()),
            joined: Arc::new(DashMap::new()),
            call_cache: Arc::new(DashMap::new()),
            #[cfg(feature = "voice-native")]
            handles: Arc::new(DashMap::new()),
        }
    }

    pub fn active_count(&self) -> usize {
        self.active.len()
    }

    pub fn seed_group_call(&self, chat_id: i64, call: tl::enums::InputGroupCall) {
        self.call_cache.insert(chat_id, call);
    }

    /// Join a Telegram group/channel via public `@username`/`t.me/name` or private invite link
    /// (`t.me/+hash`, `t.me/joinchat/hash`) across all connected assistants, caching `access_hash`.
    pub async fn join_group_link(&self, link: &str) -> Result<GcJoinReport> {
        let target = parse_join_target(link).ok_or_else(|| {
            anyhow!("Invalid link. Use https://t.me/+invite, https://t.me/joinchat/..., https://t.me/username, or @username")
        })?;
        let indices = self.pool.all_indices();
        if indices.is_empty() {
            return Err(anyhow!("No assistant sessions connected. Use /connect first."));
        }

        let mut report = GcJoinReport::default();
        for idx in indices {
            let Some(client) = self.pool.client(idx) else {
                continue;
            };
            match &target {
                JoinTarget::Invite(hash) => {
                    match client
                        .invoke(&tl::functions::messages::ImportChatInvite {
                            hash: hash.clone(),
                        })
                        .await
                    {
                        Ok(res) => {
                            if let Some((cid, title)) = self.cache_join_result_chats(res).await {
                                report.chat_id.get_or_insert(cid);
                                if !title.is_empty() && report.title.is_none() {
                                    report.title = Some(title);
                                }
                            }
                            report.joined += 1;
                        }
                        Err(e) => {
                            let msg = e.to_string();
                            let up = msg.to_ascii_uppercase();
                            if up.contains("USER_ALREADY_PARTICIPANT") {
                                report.already += 1;
                                if let Ok(inv) = client
                                    .invoke(&tl::functions::messages::CheckChatInvite {
                                        hash: hash.clone(),
                                    })
                                    .await
                                {
                                    let maybe_chat = match inv {
                                        tl::enums::ChatInvite::Already(a) => Some(a.chat),
                                        tl::enums::ChatInvite::Peek(p) => Some(p.chat),
                                        _ => None,
                                    };
                                    if let Some(chat) = maybe_chat {
                                        if let Some((cid, title)) = self.cache_single_chat(chat).await
                                        {
                                            report.chat_id.get_or_insert(cid);
                                            if !title.is_empty() && report.title.is_none() {
                                                report.title = Some(title);
                                            }
                                        }
                                    }
                                }
                            } else if up.contains("INVITE_REQUEST_SENT") {
                                report.requested += 1;
                            } else {
                                warn!("Assistant #{idx} ImportChatInvite failed: {msg}");
                                report.failed.push(format!("#{idx}: {msg}"));
                            }
                        }
                    }
                }
                JoinTarget::Username(username) => {
                    let resolved = match client
                        .invoke(&tl::functions::contacts::ResolveUsername {
                            username: username.clone(),
                            referer: None,
                        })
                        .await
                    {
                        Ok(r) => r,
                        Err(e) => {
                            let msg = e.to_string();
                            warn!("Assistant #{idx} ResolveUsername(@{username}) failed: {msg}");
                            report.failed.push(format!("#{idx}: {msg}"));
                            continue;
                        }
                    };
                    let tl::enums::contacts::ResolvedPeer::ResolvedPeer(rp) = resolved;
                    let mut target_channel: Option<(i64, i64, String)> = None;
                    for ch in rp.chats {
                        if let tl::enums::Chat::Channel(c) = &ch {
                            if let Some(ah) = c.access_hash {
                                self.db.store_access_hash(c.id, ah).await;
                                let cid = -TELEGRAM_CHANNEL_PREFIX - c.id;
                                report.chat_id.get_or_insert(cid);
                                if !c.title.is_empty() && report.title.is_none() {
                                    report.title = Some(c.title.clone());
                                }
                                target_channel = Some((c.id, ah, c.title.clone()));
                                break;
                            }
                        } else if let tl::enums::Chat::Chat(c) = &ch {
                            report.chat_id.get_or_insert(-c.id);
                            if !c.title.is_empty() && report.title.is_none() {
                                report.title = Some(c.title.clone());
                            }
                        }
                    }
                    let Some((channel_id, access_hash, title)) = target_channel else {
                        report
                            .failed
                            .push(format!("#{idx}: @{username} is not a public group/channel"));
                        continue;
                    };
                    match client
                        .invoke(&tl::functions::channels::JoinChannel {
                            for_news: false,
                            channel: tl::enums::InputChannel::InputChannel(
                                tl::types::InputChannel {
                                    channel_id,
                                    access_hash,
                                },
                            ),
                        })
                        .await
                    {
                        Ok(res) => {
                            let _ = self.cache_join_result_chats(res).await;
                            let cid = -TELEGRAM_CHANNEL_PREFIX - channel_id;
                            report.chat_id.get_or_insert(cid);
                            if !title.is_empty() && report.title.is_none() {
                                report.title = Some(title);
                            }
                            report.joined += 1;
                        }
                        Err(e) => {
                            let msg = e.to_string();
                            let up = msg.to_ascii_uppercase();
                            if up.contains("USER_ALREADY_PARTICIPANT") {
                                report.already += 1;
                            } else if up.contains("INVITE_REQUEST_SENT") {
                                report.requested += 1;
                            } else {
                                warn!("Assistant #{idx} JoinChannel(@{username}) failed: {msg}");
                                report.failed.push(format!("#{idx}: {msg}"));
                            }
                        }
                    }
                }
            }
        }
        Ok(report)
    }

    async fn cache_single_chat(&self, chat: tl::enums::Chat) -> Option<(i64, String)> {
        match chat {
            tl::enums::Chat::Channel(c) => {
                if let Some(ah) = c.access_hash {
                    self.db.store_access_hash(c.id, ah).await;
                }
                Some((-TELEGRAM_CHANNEL_PREFIX - c.id, c.title))
            }
            tl::enums::Chat::Chat(c) => Some((-c.id, c.title)),
            _ => None,
        }
    }

    async fn cache_join_result_chats(
        &self,
        res: tl::enums::messages::ChatInviteJoinResult,
    ) -> Option<(i64, String)> {
        let tl::enums::messages::ChatInviteJoinResult::Ok(ok) = res else {
            return None;
        };
        let chats = match ok.updates {
            tl::enums::Updates::Updates(u) => u.chats,
            tl::enums::Updates::Combined(u) => u.chats,
            _ => Vec::new(),
        };
        let mut first = None;
        for ch in chats {
            if let Some(pair) = self.cache_single_chat(ch).await {
                if first.is_none() {
                    first = Some(pair);
                }
            }
        }
        first
    }

    pub async fn join_chat(&self, chat_id: i64) -> Result<usize> {
        let indices = self.pool.all_indices();
        if indices.is_empty() {
            return Err(anyhow!("No assistant sessions connected"));
        }
        let mut count = 0usize;
        for idx in indices {
            if self.joined.contains_key(&(chat_id, idx)) {
                count += 1;
                continue;
            }
            let Some(client) = self.pool.client(idx) else {
                continue;
            };
            match self.resolve_group_call(&client, chat_id).await {
                Ok(call) => {
                    self.call_cache.insert(chat_id, call.clone());
                    #[cfg(feature = "voice-native")]
                    {
                        let handle = self.ensure_handle(idx);
                        match native::join_empty(&client, &handle, chat_id, &call).await {
                            Ok(()) => {
                                self.joined.insert((chat_id, idx), ());
                                count += 1;
                            }
                            Err(e) => warn!("Assistant #{idx} join failed in {chat_id}: {e}"),
                        }
                    }
                    #[cfg(not(feature = "voice-native"))]
                    {
                        let _ = call;
                        self.joined.insert((chat_id, idx), ());
                        count += 1;
                    }
                }
                Err(e) => warn!("Resolve group call failed for {chat_id} via #{idx}: {e}"),
            }
        }
        if count == 0 {
            return Err(anyhow!("No assistant could join voice chat {chat_id}"));
        }
        Ok(count)
    }

    pub async fn play_file(
        &self,
        chat_id: i64,
        file_path: &Path,
        dsp: &DspSettings,
        is_video: bool,
        loop_enabled: bool,
    ) -> Result<usize> {
        let processed = apply_ffmpeg_filters(file_path, dsp).await;
        let filtered_path = if processed != file_path {
            Some(processed.clone())
        } else {
            None
        };
        let path_str = processed.to_string_lossy().to_string();
        let indices = self.pool.all_indices();
        if indices.is_empty() {
            return Err(anyhow!("No assistant sessions connected"));
        }

        let mut started = 0usize;
        let mut last_err = String::new();
        for idx in indices {
            let Some(client) = self.pool.client(idx) else {
                continue;
            };
            let call = match self.call_cache.get(&chat_id).map(|c| c.clone()) {
                Some(c) => c,
                None => match self.resolve_group_call(&client, chat_id).await {
                    Ok(c) => {
                        self.call_cache.insert(chat_id, c.clone());
                        c
                    }
                    Err(e) => {
                        last_err = e.to_string();
                        warn!("Group call lookup failed ({chat_id}): {e}");
                        continue;
                    }
                },
            };

            let already_joined = self.joined.contains_key(&(chat_id, idx));
            #[cfg(feature = "voice-native")]
            {
                let handle = self.ensure_handle(idx);
                let res = native::play_media(
                    &client,
                    &handle,
                    chat_id,
                    &call,
                    &path_str,
                    is_video,
                    already_joined,
                )
                .await;
                match res {
                    Ok(()) => {
                        self.joined.insert((chat_id, idx), ());
                        started += 1;
                        let old_filtered = self
                            .active
                            .insert(
                                (chat_id, idx),
                                ActiveStream {
                                    chat_id,
                                    assistant_index: idx,
                                    source_path: file_path.to_path_buf(),
                                    filtered_path: filtered_path.clone(),
                                    is_video,
                                    loop_enabled,
                                },
                            )
                            .and_then(|old| old.filtered_path);
                        if let Some(old_fp) = old_filtered {
                            if Some(&old_fp) != filtered_path.as_ref() {
                                let _ = tokio::fs::remove_file(old_fp).await;
                            }
                        }
                        info!(
                            "VoiceEngine streaming {path_str} in {chat_id} via #{idx} (loop={loop_enabled})"
                        );
                    }
                    Err(e) => {
                        last_err = e.to_string();
                        self.joined.remove(&(chat_id, idx));
                        warn!("play_media failed ({chat_id}, #{idx}): {e}");
                    }
                }
            }
            #[cfg(not(feature = "voice-native"))]
            {
                let _ = (&call, &path_str, is_video, already_joined);
                self.joined.insert((chat_id, idx), ());
                self.active.insert(
                    (chat_id, idx),
                    ActiveStream {
                        chat_id,
                        assistant_index: idx,
                        source_path: file_path.to_path_buf(),
                        filtered_path: filtered_path.clone(),
                        is_video,
                        loop_enabled,
                    },
                );
                started += 1;
            }
        }
        if started == 0 {
            let reason = if last_err.is_empty() {
                "unknown error".to_string()
            } else {
                last_err
            };
            return Err(anyhow!("{reason}"));
        }
        Ok(started)
    }

    pub async fn stop_all(&self, chat_id: Option<i64>) -> usize {
        let keys: Vec<(i64, usize)> = self
            .active
            .iter()
            .filter(|e| chat_id.map_or(true, |c| e.key().0 == c))
            .map(|e| *e.key())
            .collect();
        let mut stopped = 0usize;
        let mut to_delete: Vec<PathBuf> = Vec::new();
        for key in keys {
            if let Some((_, st)) = self.active.remove(&key) {
                #[cfg(feature = "voice-native")]
                if let Some(h) = self.handles.get(&st.assistant_index) {
                    let _ = h.stop(ntg_chat_id(st.chat_id)).await;
                }
                self.joined.remove(&key);
                if let Some(client) = self.pool.client(st.assistant_index) {
                    if let Some(call) = self.call_cache.get(&st.chat_id).map(|c| c.clone()) {
                        let _ = client
                            .invoke(&tl::functions::phone::LeaveGroupCall { call, source: 0 })
                            .await;
                    }
                }
                if let Some(fp) = st.filtered_path {
                    to_delete.push(fp);
                }
                stopped += 1;
            }
        }
        // Clean up orphan filtered temp files without removing user sources.
        to_delete.sort();
        to_delete.dedup();
        for p in to_delete {
            let _ = tokio::fs::remove_file(p).await;
        }
        stopped
    }

    pub async fn leave_chat(&self, chat_id: i64) -> usize {
        let stopped = self.stop_all(Some(chat_id)).await;
        // Also clear any joined-but-idle assistant entries for this chat.
        let idle_keys: Vec<(i64, usize)> = self
            .joined
            .iter()
            .filter(|e| e.key().0 == chat_id)
            .map(|e| *e.key())
            .collect();
        for key in idle_keys {
            self.joined.remove(&key);
            #[cfg(feature = "voice-native")]
            if let Some(h) = self.handles.get(&key.1) {
                let _ = h.stop(ntg_chat_id(chat_id)).await;
            }
        }
        self.call_cache.remove(&chat_id);
        stopped
    }

    /// Update `loop_enabled` flag on all currently active streams.
    pub fn set_active_loop(&self, enabled: bool) {
        for mut e in self.active.iter_mut() {
            e.loop_enabled = enabled;
        }
    }

    /// Re-render and hot-swap active streams in-place when DSP/pitch settings change.
    pub async fn reapply_dsp(&self, dsp: &DspSettings) -> usize {
        use std::collections::HashMap;
        let mut chats: HashMap<i64, (PathBuf, bool, bool)> = HashMap::new();
        for e in self.active.iter() {
            let st = e.value();
            chats.entry(st.chat_id).or_insert_with(|| {
                (st.source_path.clone(), st.is_video, st.loop_enabled)
            });
        }
        let mut updated = 0usize;
        for (chat_id, (source_path, is_video, loop_enabled)) in chats {
            if !source_path.exists() {
                continue;
            }
            match self
                .play_file(chat_id, &source_path, dsp, is_video, loop_enabled)
                .await
            {
                Ok(n) => updated += n,
                Err(e) => warn!("Live DSP reapply failed in {chat_id}: {e}"),
            }
        }
        updated
    }

    /// Stop and forget all streams/joins belonging to a disconnected/logged-out assistant.
    pub async fn purge_assistant(&self, assistant_index: usize) {
        let keys: Vec<(i64, usize)> = self
            .active
            .iter()
            .filter(|e| e.key().1 == assistant_index)
            .map(|e| *e.key())
            .collect();
        for key in keys {
            if let Some((_, st)) = self.active.remove(&key) {
                #[cfg(feature = "voice-native")]
                if let Some(h) = self.handles.get(&assistant_index) {
                    let _ = h.stop(ntg_chat_id(st.chat_id)).await;
                }
                if let Some(fp) = st.filtered_path {
                    let _ = tokio::fs::remove_file(fp).await;
                }
            }
        }
        let jkeys: Vec<(i64, usize)> = self
            .joined
            .iter()
            .filter(|e| e.key().1 == assistant_index)
            .map(|e| *e.key())
            .collect();
        for k in jkeys {
            self.joined.remove(&k);
        }
        #[cfg(feature = "voice-native")]
        self.handles.remove(&assistant_index);
    }

    async fn resolve_channel_access_hash(
        &self,
        client: &ferogram::Client,
        channel_id: i64,
    ) -> Option<i64> {
        if let Some(ah) = self.db.cached_access_hash(channel_id) {
            if ah != 0 {
                return Some(ah);
            }
        }
        // Scan assistant dialogs once to hydrate real channel access_hashes into MongoDB.
        if let Ok(res) = client
            .invoke(&tl::functions::messages::GetDialogs {
                exclude_pinned: false,
                folder_id: None,
                offset_date: 0,
                offset_id: 0,
                offset_peer: tl::enums::InputPeer::Empty,
                limit: 100,
                hash: 0,
            })
            .await
        {
            let chats = match res {
                tl::enums::messages::Dialogs::Dialogs(d) => d.chats,
                tl::enums::messages::Dialogs::Slice(d) => d.chats,
                tl::enums::messages::Dialogs::NotModified(_) => Vec::new(),
            };
            let mut found = None;
            for ch in chats {
                if let tl::enums::Chat::Channel(c) = ch {
                    if let Some(ah) = c.access_hash {
                        self.db.store_access_hash(c.id, ah).await;
                        if c.id == channel_id {
                            found = Some(ah);
                        }
                    }
                }
            }
            return found;
        }
        None
    }

    async fn resolve_group_call(
        &self,
        client: &ferogram::Client,
        chat_id: i64,
    ) -> Result<tl::enums::InputGroupCall> {
        if let Some(cached) = self.call_cache.get(&chat_id).map(|c| c.clone()) {
            return Ok(cached);
        }
        if chat_id < -TELEGRAM_CHANNEL_PREFIX {
            let channel_id = -(chat_id + TELEGRAM_CHANNEL_PREFIX);
            let mut access_hash = self
                .resolve_channel_access_hash(client, channel_id)
                .await
                .unwrap_or(0);
            if access_hash == 0 {
                return Err(anyhow!(
                    "assistant_not_in_chat: assistant cannot see group {chat_id}"
                ));
            }
            let first = client
                .invoke(&tl::functions::channels::GetFullChannel {
                    channel: tl::enums::InputChannel::InputChannel(tl::types::InputChannel {
                        channel_id,
                        access_hash,
                    }),
                })
                .await;
            let full = match first {
                Ok(f) => f,
                Err(_) => {
                    // Refresh dialogs once in case access_hash rotated/went stale.
                    if let Ok(res) = client
                        .invoke(&tl::functions::messages::GetDialogs {
                            exclude_pinned: false,
                            folder_id: None,
                            offset_date: 0,
                            offset_id: 0,
                            offset_peer: tl::enums::InputPeer::Empty,
                            limit: 100,
                            hash: 0,
                        })
                        .await
                    {
                        let chats = match res {
                            tl::enums::messages::Dialogs::Dialogs(d) => d.chats,
                            tl::enums::messages::Dialogs::Slice(d) => d.chats,
                            tl::enums::messages::Dialogs::NotModified(_) => Vec::new(),
                        };
                        for ch in chats {
                            if let tl::enums::Chat::Channel(c) = ch {
                                if let Some(ah) = c.access_hash {
                                    self.db.store_access_hash(c.id, ah).await;
                                    if c.id == channel_id {
                                        access_hash = ah;
                                    }
                                }
                            }
                        }
                    }
                    client
                        .invoke(&tl::functions::channels::GetFullChannel {
                            channel: tl::enums::InputChannel::InputChannel(
                                tl::types::InputChannel {
                                    channel_id,
                                    access_hash,
                                },
                            ),
                        })
                        .await
                        .map_err(|e| anyhow!("assistant_not_in_chat: {e}"))?
                }
            };
            let tl::enums::messages::ChatFull::ChatFull(cf) = full;
            if let tl::enums::ChatFull::ChannelFull(full_ch) = cf.full_chat {
                if let Some(call) = full_ch.call {
                    return Ok(call);
                }
            }
            return Err(anyhow!("no_active_vc: no active voice chat in {chat_id}"));
        }
        let cid = -chat_id;
        let full = client
            .invoke(&tl::functions::messages::GetFullChat { chat_id: cid })
            .await
            .map_err(|e| anyhow!("assistant_not_in_chat: {e}"))?;
        let tl::enums::messages::ChatFull::ChatFull(cf) = full;
        if let tl::enums::ChatFull::ChatFull(fc) = cf.full_chat {
            if let Some(call) = fc.call {
                return Ok(call);
            }
        }
        Err(anyhow!("no_active_vc: no active voice chat in {chat_id}"))
    }

    #[cfg(feature = "voice-native")]
    fn ensure_handle(&self, index: usize) -> native::NtgHandle {
        if let Some(h) = self.handles.get(&index) {
            return h.clone();
        }
        let h = native::NtgHandle::spawn();
        let mut rx = h.subscribe_ended();
        let engine = self.clone();
        tokio::spawn(async move {
            while let Ok(chat_id) = rx.recv().await {
                if let Some(st) = engine.active.get(&(chat_id, index)).map(|v| v.clone()) {
                    if st.loop_enabled {
                        info!("Auto-looping stream in {chat_id} via #{index}");
                        let dsp = engine.db.dsp().await;
                        if let Err(e) = engine
                            .play_file(chat_id, &st.source_path, &dsp, st.is_video, true)
                            .await
                        {
                            warn!("Auto-loop failed in {chat_id}: {e}");
                        }
                    } else {
                        engine.active.remove(&(chat_id, index));
                    }
                }
            }
        });
        self.handles.insert(index, h.clone());
        h
    }
}

#[cfg(feature = "voice-native")]
mod native {
    use anyhow::{anyhow, Result};
    use dashmap::DashMap;
    use ferogram_tl_types as tl;
    use ntgcalls::{
        AudioDescription, ConnectionState, Format, MediaDescription, MediaSource, NTgCalls,
        StreamMode, VideoDescription,
    };
    use std::rc::Rc;
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::sync::{broadcast, mpsc, oneshot};

    enum Cmd {
        CreateCall(i64, oneshot::Sender<Result<String>>),
        Connect(i64, String, bool, oneshot::Sender<Result<()>>),
        SetSources(i64, StreamMode, MediaDescription, oneshot::Sender<Result<()>>),
        Stop(i64, oneshot::Sender<Result<()>>),
    }

    #[derive(Clone)]
    pub struct NtgHandle {
        tx: mpsc::UnboundedSender<Cmd>,
        pending: Arc<DashMap<i64, oneshot::Sender<std::result::Result<(), String>>>>,
        ended_tx: broadcast::Sender<i64>,
    }

    impl NtgHandle {
        pub fn spawn() -> Self {
            let (tx, mut rx) = mpsc::unbounded_channel::<Cmd>();
            let pending: Arc<DashMap<i64, oneshot::Sender<std::result::Result<(), String>>>> =
                Arc::new(DashMap::new());
            let (ended_tx, _) = broadcast::channel::<i64>(64);
            let pending_cb = Arc::clone(&pending);
            let ended_cb = ended_tx.clone();
            std::thread::Builder::new()
                .name("vcf-ntg".to_string())
                .spawn(move || {
                    let rt = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                        .expect("ntgcalls thread runtime");
                    let local = tokio::task::LocalSet::new();
                    local.block_on(&rt, async move {
                        let mut ntg = NTgCalls::new();
                        ntg.on_connection_change(move |id, info| match info.state {
                            ConnectionState::Connected => {
                                if let Some((_, w)) = pending_cb.remove(&id) {
                                    let _ = w.send(Ok(()));
                                }
                            }
                            ConnectionState::Failed
                            | ConnectionState::Timeout
                            | ConnectionState::Closed => {
                                if let Some((_, w)) = pending_cb.remove(&id) {
                                    let _ = w.send(Err(format!("WebRTC {:?}", info.state)));
                                }
                            }
                            ConnectionState::Connecting => {}
                        });
                        ntg.on_stream_end(move |id, _stream_type, _device| {
                            let _ = ended_cb.send(id);
                        });
                        let ntg = Rc::new(ntg);
                        while let Some(cmd) = rx.recv().await {
                            let n = Rc::clone(&ntg);
                            tokio::task::spawn_local(async move {
                                match cmd {
                                    Cmd::CreateCall(id, r) => {
                                        let _ = r.send(n.create_call(id).await.map_err(|e| anyhow!("{e}")));
                                    }
                                    Cmd::Connect(id, p, pres, r) => {
                                        let _ = r.send(n.connect(id, &p, pres).await.map_err(|e| anyhow!("{e}")));
                                    }
                                    Cmd::SetSources(id, m, d, r) => {
                                        let _ = r.send(n.set_stream_sources(id, m, &d).await.map_err(|e| anyhow!("{e}")));
                                    }
                                    Cmd::Stop(id, r) => {
                                        let _ = r.send(n.stop(id).await.map_err(|e| anyhow!("{e}")));
                                    }
                                }
                            });
                        }
                    });
                })
                .expect("spawn ntgcalls thread");
            Self {
                tx,
                pending,
                ended_tx,
            }
        }

        pub fn subscribe_ended(&self) -> broadcast::Receiver<i64> {
            self.ended_tx.subscribe()
        }

        pub async fn create_call(&self, id: i64) -> Result<String> {
            let (tx, rx) = oneshot::channel();
            self.tx.send(Cmd::CreateCall(id, tx)).map_err(|_| anyhow!("ntg dead"))?;
            rx.await?
        }

        pub async fn connect_and_wait(&self, id: i64, params: String) -> Result<()> {
            let (wtx, wrx) = oneshot::channel();
            self.pending.insert(id, wtx);
            let (tx, rx) = oneshot::channel();
            self.tx
                .send(Cmd::Connect(id, params, false, tx))
                .map_err(|_| anyhow!("ntg dead"))?;
            rx.await??;
            match tokio::time::timeout(Duration::from_secs(12), wrx).await {
                Ok(Ok(Ok(()))) => Ok(()),
                Ok(Ok(Err(e))) => Err(anyhow!("{e}")),
                Ok(Err(_)) => Err(anyhow!("connect waiter cancelled")),
                Err(_) => {
                    self.pending.remove(&id);
                    Err(anyhow!("WebRTC connect timeout"))
                }
            }
        }

        pub async fn set_sources(&self, id: i64, media: MediaDescription) -> Result<()> {
            let (tx, rx) = oneshot::channel();
            self.tx
                .send(Cmd::SetSources(id, StreamMode::Capture, media, tx))
                .map_err(|_| anyhow!("ntg dead"))?;
            rx.await?
        }

        pub async fn stop(&self, id: i64) -> Result<()> {
            let (tx, rx) = oneshot::channel();
            self.tx.send(Cmd::Stop(id, tx)).map_err(|_| anyhow!("ntg dead"))?;
            rx.await?
        }
    }

    pub async fn join_empty(
        client: &ferogram::Client,
        handle: &NtgHandle,
        chat_id: i64,
        call: &tl::enums::InputGroupCall,
    ) -> Result<()> {
        let params = handle.create_call(chat_id).await?;
        let res = client
            .invoke(&tl::functions::phone::JoinGroupCall {
                muted: false,
                video_stopped: true,
                call: call.clone(),
                join_as: tl::enums::InputPeer::PeerSelf,
                invite_hash: None,
                public_key: None,
                block: None,
                params: tl::enums::DataJson::DataJson(tl::types::DataJson { data: params }),
            })
            .await
            .map_err(|e| anyhow!("JoinGroupCall failed: {e}"))?;

        let transport_params = extract_join_params(&res)
            .ok_or_else(|| anyhow!("missing join transport params"))?;
        handle.connect_and_wait(chat_id, transport_params).await
    }

    pub async fn play_media(
        client: &ferogram::Client,
        handle: &NtgHandle,
        chat_id: i64,
        call: &tl::enums::InputGroupCall,
        path: &str,
        is_video: bool,
        already_joined: bool,
    ) -> Result<()> {
        if !already_joined {
            join_empty(client, handle, chat_id, call).await?;
        }
        let audio = AudioDescription {
            media_source: MediaSource::File,
            sample_rate: 48_000,
            channel_count: 2,
            input: path.to_string(),
            keep_open: false,
            bitrate: Some(128_000),
            format: Some(Format::Auto),
            max_delay_ms: None,
        };
        let media = if is_video {
            let quoted = format!("\"{}\"", path.replace('"', ""));
            MediaDescription {
                microphone: Some(audio),
                speaker: None,
                camera: Some(VideoDescription {
                    media_source: MediaSource::Shell,
                    width: 1280,
                    height: 720,
                    fps: 30,
                    input: format!(
                        "ffmpeg -v error -i {quoted} -an -f rawvideo -pix_fmt yuv420p -vf scale=1280:720:force_original_aspect_ratio=decrease,pad=1280:720:-1:-1:color=black,fps=30 pipe:1"
                    ),
                    keep_open: false,
                    format: Some(Format::I420),
                }),
                screen: None,
            }
        } else {
            MediaDescription {
                microphone: Some(audio),
                speaker: None,
                camera: None,
                screen: None,
            }
        };
        handle.set_sources(chat_id, media).await
    }

    fn extract_join_params(updates: &tl::enums::Updates) -> Option<String> {
        let list: &[tl::enums::Update] = match updates {
            tl::enums::Updates::Updates(u) => &u.updates,
            tl::enums::Updates::Combined(u) => &u.updates,
            tl::enums::Updates::UpdateShort(u) => std::slice::from_ref(&u.update),
            _ => return None,
        };
        for upd in list {
            if let tl::enums::Update::GroupCallConnection(c) = upd {
                let tl::enums::DataJson::DataJson(j) = &c.params;
                return Some(j.data.clone());
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_public_and_private_join_links() {
        assert_eq!(
            parse_join_target("https://t.me/+AbCdEfGh123"),
            Some(JoinTarget::Invite("AbCdEfGh123".into()))
        );
        assert_eq!(
            parse_join_target("t.me/joinchat/ZzYyXx_12345?foo=bar"),
            Some(JoinTarget::Invite("ZzYyXx_12345".into()))
        );
        assert_eq!(
            parse_join_target("+InviteHash99"),
            Some(JoinTarget::Invite("InviteHash99".into()))
        );
        assert_eq!(
            parse_join_target("https://t.me/MyTestGroup/123"),
            Some(JoinTarget::Username("MyTestGroup".into()))
        );
        assert_eq!(
            parse_join_target("@MyTestGroup"),
            Some(JoinTarget::Username("MyTestGroup".into()))
        );
        assert_eq!(parse_join_target("https://t.me/c/123456789/10"), None);
        assert_eq!(parse_join_target(""), None);
    }
}
