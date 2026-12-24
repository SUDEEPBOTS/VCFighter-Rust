//! Native Telegram Voice Chat engine built on `ntgcalls` (4.0.0-beta07) + `ferogram`.
//!
//! Uses a single persistent `LocalSet` thread per assistant (`NTgCalls` is `!Send`),
//! caches `InputGroupCall` in RAM, and streams DSP-processed audio files cleanly.

use crate::config::DspSettings;
use crate::db::Db;
use crate::dsp::apply_ffmpeg_filters;
use crate::userbot::AssistantPool;
use anyhow::{anyhow, Result};
use dashmap::DashMap;
use ferogram_tl_types as tl;
use std::path::Path;
use std::sync::Arc;
use tracing::{info, warn};

const TELEGRAM_CHANNEL_PREFIX: i64 = 1_000_000_000_000;

#[inline]
pub fn ntg_chat_id(chat_id: i64) -> i64 {
    chat_id
}

#[derive(Clone)]
pub struct ActiveStream {
    pub chat_id: i64,
    pub assistant_index: usize,
    pub file_path: String,
    pub is_video: bool,
    pub loop_enabled: bool,
}

#[derive(Clone)]
pub struct VoiceEngine {
    db: Db,
    pool: AssistantPool,
    active: Arc<DashMap<i64, ActiveStream>>,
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

    pub async fn join_chat(&self, chat_id: i64) -> Result<usize> {
        let indices = self.pool.all_indices();
        if indices.is_empty() {
            return Err(anyhow!("No assistant sessions connected"));
        }
        let mut joined = 0usize;
        for idx in indices {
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
                                joined += 1;
                                self.active.insert(
                                    chat_id,
                                    ActiveStream {
                                        chat_id,
                                        assistant_index: idx,
                                        file_path: String::new(),
                                        is_video: false,
                                        loop_enabled: false,
                                    },
                                );
                            }
                            Err(e) => warn!("Assistant #{idx} join failed in {chat_id}: {e}"),
                        }
                    }
                    #[cfg(not(feature = "voice-native"))]
                    {
                        let _ = call;
                        joined += 1;
                    }
                }
                Err(e) => warn!("Resolve group call failed for {chat_id} via #{idx}: {e}"),
            }
        }
        if joined == 0 {
            return Err(anyhow!("No assistant could join voice chat {chat_id}"));
        }
        Ok(joined)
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
        let path_str = processed.to_string_lossy().to_string();
        let indices = self.pool.all_indices();
        if indices.is_empty() {
            return Err(anyhow!("No assistant sessions connected"));
        }

        let mut started = 0usize;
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
                        warn!("Group call lookup failed ({chat_id}): {e}");
                        continue;
                    }
                },
            };

            #[cfg(feature = "voice-native")]
            {
                let handle = self.ensure_handle(idx);
                match native::play_media(&client, &handle, chat_id, &call, &path_str, is_video).await
                {
                    Ok(()) => {
                        started += 1;
                        self.active.insert(
                            chat_id,
                            ActiveStream {
                                chat_id,
                                assistant_index: idx,
                                file_path: path_str.clone(),
                                is_video,
                                loop_enabled,
                            },
                        );
                        info!("VoiceEngine streaming {path_str} in {chat_id} via #{idx}");
                    }
                    Err(e) => warn!("play_media failed ({chat_id}, #{idx}): {e}"),
                }
            }
            #[cfg(not(feature = "voice-native"))]
            {
                let _ = (&call, &path_str, is_video, loop_enabled);
                started += 1;
            }
        }
        if started == 0 {
            return Err(anyhow!("Failed to start stream in {chat_id}"));
        }
        Ok(started)
    }

    pub async fn stop_all(&self, chat_id: Option<i64>) -> usize {
        let targets: Vec<i64> = match chat_id {
            Some(c) => vec![c],
            None => self.active.iter().map(|e| *e.key()).collect(),
        };
        let mut stopped = 0usize;
        for cid in targets {
            if let Some((_, st)) = self.active.remove(&cid) {
                #[cfg(feature = "voice-native")]
                if let Some(h) = self.handles.get(&st.assistant_index) {
                    let _ = h.stop(ntg_chat_id(cid)).await;
                }
                if let Some(client) = self.pool.client(st.assistant_index) {
                    if let Some(call) = self.call_cache.get(&cid).map(|c| c.clone()) {
                        let _ = client
                            .invoke(&tl::functions::phone::LeaveGroupCall { call, source: 0 })
                            .await;
                    }
                }
                stopped += 1;
            }
        }
        stopped
    }

    pub async fn leave_chat(&self, chat_id: i64) -> usize {
        self.call_cache.remove(&chat_id);
        self.stop_all(Some(chat_id)).await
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
            let access_hash = self.db.cached_access_hash(channel_id).unwrap_or(0);
            let full = client
                .invoke(&tl::functions::channels::GetFullChannel {
                    channel: tl::enums::InputChannel::InputChannel(tl::types::InputChannel {
                        channel_id,
                        access_hash,
                    }),
                })
                .await
                .map_err(|e| anyhow!("GetFullChannel({channel_id}) failed: {e}"))?;
            let tl::enums::messages::ChatFull::ChatFull(cf) = full;
            if let tl::enums::ChatFull::ChannelFull(full_ch) = cf.full_chat {
                if let Some(call) = full_ch.call {
                    return Ok(call);
                }
            }
            return Err(anyhow!("No active group call in channel {chat_id}"));
        }
        let cid = -chat_id;
        let full = client
            .invoke(&tl::functions::messages::GetFullChat { chat_id: cid })
            .await
            .map_err(|e| anyhow!("GetFullChat({cid}) failed: {e}"))?;
        let tl::enums::messages::ChatFull::ChatFull(cf) = full;
        if let tl::enums::ChatFull::ChatFull(fc) = cf.full_chat {
            if let Some(call) = fc.call {
                return Ok(call);
            }
        }
        Err(anyhow!("No active group call in chat {chat_id}"))
    }

    #[cfg(feature = "voice-native")]
    fn ensure_handle(&self, index: usize) -> native::NtgHandle {
        if let Some(h) = self.handles.get(&index) {
            return h.clone();
        }
        let h = native::NtgHandle::spawn();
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
    use tokio::sync::{mpsc, oneshot};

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
    }

    impl NtgHandle {
        pub fn spawn() -> Self {
            let (tx, mut rx) = mpsc::unbounded_channel::<Cmd>();
            let pending: Arc<DashMap<i64, oneshot::Sender<std::result::Result<(), String>>>> =
                Arc::new(DashMap::new());
            let pending_cb = Arc::clone(&pending);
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
            Self { tx, pending }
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
    ) -> Result<()> {
        let _ = join_empty(client, handle, chat_id, call).await;
        let audio = AudioDescription {
            media_source: MediaSource::File,
            sample_rate: 48_000,
            channel_count: 2,
            input: path.to_string(),
            keep_open: false,
            bitrate: Some(96_000),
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
