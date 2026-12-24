//! Command router, interactive Connect wizard (`Manual` + native built-in MTProto Phone/OTP/2FA),
//! inline panel callbacks, and adaptive Premium emoji resolver.

use crate::bot_api::BotApi;
use crate::config::{DspSettings, EmojiMode, FxMode, Perm, PitchMode, StreamMode};
use crate::db::{unix_now, UserbotRecord};
use crate::login::{start_phone_login, submit_2fa, submit_otp, LoginState, StepResult};
use crate::state::AppState;
use crate::ui::emoji::{escape_html, EmojiCtx};
use crate::ui::rich::{
    build_audio_card, build_config_card, build_connect_card, build_dsp_card, build_help_card,
    build_ping_card, build_start_card, build_sudo_perms_card, build_targets_card,
    build_userbots_card, BtnStyle, RichButton, RichCard,
};
use dashmap::DashMap;
use ferogram_tl_types as tl;
use once_cell::sync::Lazy;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use sysinfo::{Pid, System};
use tracing::{info, warn};

const USER_CACHE_TTL: Duration = Duration::from_secs(600);
const CONNECT_TTL: Duration = Duration::from_secs(600);

/// Cached `(is_premium, display_name, fetched_at)` keyed by Telegram `user_id`.
static USER_CACHE: Lazy<DashMap<i64, (bool, String, Instant)>> = Lazy::new(DashMap::new);

#[derive(Debug, Clone)]
enum ConnectStep {
    AwaitManualSession,
    AwaitPhone,
    AwaitOtp,
    Await2fa,
    AwaitTargetId,
}

/// Active interactive Connect wizard state per owner DM `user_id`.
static CONNECT_FLOWS: Lazy<DashMap<i64, (ConnectStep, Instant)>> = Lazy::new(DashMap::new);
/// Live temporary MTProto login handles owned per owner DM `user_id`.
static LOGIN_SESSIONS: Lazy<DashMap<i64, LoginState>> = Lazy::new(DashMap::new);

pub fn peer_to_bot_api_id(peer: &tl::enums::Peer) -> i64 {
    match peer {
        tl::enums::Peer::Channel(c) => -1_000_000_000_000 - c.channel_id,
        tl::enums::Peer::Chat(c) => -c.chat_id,
        tl::enums::Peer::User(u) => u.user_id,
    }
}

/// Resolve `(is_premium, first_name)` via MTProto and cache in RAM with a 10-minute TTL
/// so changes to a user's Telegram Premium status take effect automatically.
pub async fn resolve_user_meta(client: &ferogram::Client, user_id: i64) -> (bool, String) {
    if let Some(cached) = USER_CACHE.get(&user_id) {
        let (prem, name, at) = cached.value();
        if at.elapsed() < USER_CACHE_TTL {
            return (*prem, name.clone());
        }
    }
    if user_id > 0 {
        if let Ok(Ok(mut list)) = tokio::time::timeout(
            Duration::from_secs(2),
            client.get_users_by_id(&[user_id]),
        )
        .await
        {
            if let Some(Some(u)) = list.pop() {
                if let tl::enums::User::User(tu) = &u.raw {
                    let meta = (
                        tu.premium,
                        tu.first_name
                            .clone()
                            .unwrap_or_else(|| format!("User {user_id}")),
                    );
                    USER_CACHE.insert(user_id, (meta.0, meta.1.clone(), Instant::now()));
                    return meta;
                }
            }
        }
    }
    (false, format!("User {user_id}"))
}

async fn emoji_ctx_for(state: &AppState, user_is_premium: bool) -> EmojiCtx {
    let settings = state.db.settings().await;
    EmojiCtx::new(settings.emoji_mode.should_use_premium(user_is_premium))
}

fn spawn_dsp_reapply(state: &AppState, dsp: DspSettings) {
    if state.voice.active_count() == 0 {
        return;
    }
    let voice = state.voice.clone();
    tokio::spawn(async move {
        let updated = voice.reapply_dsp(&dsp).await;
        if updated > 0 {
            info!("Hot-swapped DSP ({}) on {updated} active stream(s)", dsp.profile_name());
        }
    });
}

fn cancel_card(ctx: EmojiCtx, html: String) -> RichCard {
    RichCard {
        html,
        buttons: vec![vec![RichButton::cb_styled(
            ctx,
            Some("CLOSE"),
            "Cancel",
            "connect:cancel",
            Some(BtnStyle::Danger),
        )]],
        premium_used: ctx.premium,
    }
}

async fn clear_connect_flow(user_id: i64) {
    CONNECT_FLOWS.remove(&user_id);
    if let Some((_, ls)) = LOGIN_SESSIONS.remove(&user_id) {
        ls.cancel();
    }
}

async fn finalize_assistant_session(
    bot_api: &BotApi,
    state: &AppState,
    chat_id: i64,
    sender_id: i64,
    session_str: &str,
    ctx: EmojiCtx,
) {
    match state
        .pool
        .add_session(session_str, state.cfg.api_id, &state.cfg.api_hash)
        .await
    {
        Ok((idx, uid, dc, rtt)) => {
            let _ = state
                .db
                .save_userbot(&UserbotRecord {
                    session_string: session_str.trim().to_string(),
                    phone: String::new(),
                    added_by: sender_id,
                    added_at: unix_now(),
                    active: true,
                })
                .await;
            let card = RichCard {
                html: format!(
                    "{} <b>Assistant Connected</b>\n<blockquote>{} <b>Slot:</b> <code>#{idx}</code>\n{} <b>User ID:</b> <code>{uid}</code>\n{} <b>DC{dc}:</b> <code>{rtt} ms</code></blockquote>",
                    ctx.icon("CHECK"),
                    ctx.icon("BOT"),
                    ctx.icon("USER"),
                    ctx.icon("PING"),
                ),
                buttons: vec![vec![
                    RichButton::cb_styled(ctx, Some("USERS"), "Assistants", "panel:userbots", Some(BtnStyle::Primary)),
                    RichButton::cb_styled(ctx, Some("KEY"), "Connect Another", "panel:connect", Some(BtnStyle::Success)),
                ]],
                premium_used: ctx.premium,
            };
            let _ = bot_api.send_card(chat_id, None, &card).await;
        }
        Err(e) => {
            bot_api
                .send_text(
                    chat_id,
                    None,
                    &format!(
                        "{} Failed to connect assistant: <code>{}</code>",
                        ctx.icon("CLOSE"),
                        escape_html(&e.to_string())
                    ),
                    ctx,
                )
                .await;
        }
    }
}

pub async fn handle_new_message(
    bot_client: Arc<ferogram::Client>,
    bot_api: BotApi,
    state: Arc<AppState>,
    raw_msg: ferogram::update::IncomingMessage,
) {
    if raw_msg.outgoing() {
        return;
    }
    let Some(peer) = raw_msg.peer_id() else {
        return;
    };
    let chat_id = peer_to_bot_api_id(peer);

    // Seed live InputGroupCall when a voice chat starts, clean up when it ends.
    if let Some(tl::enums::MessageAction::GroupCall(gc)) = raw_msg.action() {
        if gc.duration.is_none() {
            state.voice.seed_group_call(chat_id, gc.call.clone());
        } else {
            let _ = state.voice.leave_chat(chat_id).await;
        }
        return;
    }

    let sender_id = raw_msg.sender_user_id().unwrap_or(0);
    let msg_id = raw_msg.id();
    let is_private = matches!(peer, tl::enums::Peer::User(_));
    let (user_premium, user_name) = resolve_user_meta(&bot_client, sender_id).await;
    let ctx = emoji_ctx_for(&state, user_premium).await;

    // Handle commands first (including /cancel).
    if let Some(text) = raw_msg.text() {
        if let Some((cmd, args)) = parse_command(text) {
            dispatch_command(
                &bot_client,
                &bot_api,
                &state,
                &raw_msg,
                chat_id,
                sender_id,
                msg_id,
                is_private,
                user_premium,
                &user_name,
                ctx,
                &cmd,
                args,
            )
            .await;
            return;
        }
    }

    // Interactive DM Connect / Target wizard steps.
    if is_private {
        if let Some(text) = raw_msg.text() {
            let maybe_step = CONNECT_FLOWS.get(&sender_id).and_then(|e| {
                let (step, at) = e.value();
                if at.elapsed() < CONNECT_TTL {
                    Some(step.clone())
                } else {
                    None
                }
            });
            if let Some(step) = maybe_step {
                let needed = if matches!(step, ConnectStep::AwaitTargetId) {
                    Perm::Targets
                } else {
                    Perm::Connect
                };
                if state.has_perm(sender_id, needed).await {
                    handle_connect_input(&bot_api, &state, chat_id, sender_id, msg_id, text, step, ctx)
                        .await;
                    return;
                }
                clear_connect_flow(sender_id).await;
            }
            CONNECT_FLOWS.remove(&sender_id);
        }
    }

    // Handle direct DM voice/audio streaming when in DM mode.
    if is_private && state.has_perm(sender_id, Perm::Voice).await {
        let settings = state.db.settings().await;
        if settings.mode == StreamMode::Dm && is_playable_media(&raw_msg).is_some() {
            stream_message_media(
                &bot_client,
                &bot_api,
                &state,
                &raw_msg,
                chat_id,
                sender_id,
                msg_id,
                None,
                ctx,
            )
            .await;
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn handle_connect_input(
    bot_api: &BotApi,
    state: &AppState,
    chat_id: i64,
    sender_id: i64,
    msg_id: i32,
    raw_text: &str,
    step: ConnectStep,
    ctx: EmojiCtx,
) {
    let text = raw_text.trim();
    match step {
        ConnectStep::AwaitManualSession => {
            clear_connect_flow(sender_id).await;
            bot_api.delete_message(chat_id, msg_id).await;
            finalize_assistant_session(bot_api, state, chat_id, sender_id, text, ctx).await;
        }
        ConnectStep::AwaitTargetId => {
            let Ok(target_id) = text.parse::<i64>() else {
                let c = cancel_card(
                    ctx,
                    format!(
                        "{} Please enter a valid chat ID (e.g. <code>-1001234567890</code>).",
                        ctx.icon("WARN")
                    ),
                );
                let _ = bot_api.send_card(chat_id, None, &c).await;
                return;
            };
            clear_connect_flow(sender_id).await;
            let _ = state.db.upsert_target(target_id, "").await;
            let card = build_targets_card(ctx, &state.db.list_targets().await);
            let _ = bot_api.send_card(chat_id, None, &card).await;
        }
        ConnectStep::AwaitPhone => {
            let phone = text.replace([' ', '-'], "");
            if !phone.starts_with('+') || phone.len() < 8 {
                let c = cancel_card(
                    ctx,
                    format!(
                        "{} Please enter a valid phone number with country code, e.g. <code>+919876543210</code>.",
                        ctx.icon("WARN")
                    ),
                );
                let _ = bot_api.send_card(chat_id, None, &c).await;
                return;
            }
            match start_phone_login(state.cfg.api_id, &state.cfg.api_hash, &phone).await {
                Ok(login_state) => {
                    LOGIN_SESSIONS.insert(sender_id, login_state);
                    CONNECT_FLOWS.insert(sender_id, (ConnectStep::AwaitOtp, Instant::now()));
                    let c = cancel_card(
                        ctx,
                        format!(
                            "{} <b>OTP Sent</b>\n<blockquote>{} Enter the verification code sent to Telegram for <code>{}</code>.\n(Spaces are fine, e.g. <code>1 2 3 4 5</code>)</blockquote>",
                            ctx.icon("SEND"),
                            ctx.icon("KEY"),
                            escape_html(&phone)
                        ),
                    );
                    let _ = bot_api.send_card(chat_id, None, &c).await;
                }
                Err(e) => {
                    clear_connect_flow(sender_id).await;
                    bot_api
                        .send_text(
                            chat_id,
                            None,
                            &format!(
                                "{} Could not send OTP: <code>{}</code>",
                                ctx.icon("CLOSE"),
                                escape_html(&e.to_string())
                            ),
                            ctx,
                        )
                        .await;
                }
            }
        }
        ConnectStep::AwaitOtp => {
            bot_api.delete_message(chat_id, msg_id).await;
            let Some((_, ls)) = LOGIN_SESSIONS.remove(&sender_id) else {
                clear_connect_flow(sender_id).await;
                bot_api
                    .send_text(chat_id, None, &format!("{} Login session expired. Tap Connect again.", ctx.icon("WARN")), ctx)
                    .await;
                return;
            };
            match submit_otp(ls, text).await {
                Ok((Some(kept), _)) => {
                    LOGIN_SESSIONS.insert(sender_id, kept);
                    let c = cancel_card(
                        ctx,
                        format!("{} Please send the numeric OTP digits (e.g. <code>1 2 3 4 5</code>).", ctx.icon("WARN")),
                    );
                    let _ = bot_api.send_card(chat_id, None, &c).await;
                }
                Ok((None, StepResult::Need2fa { next })) => {
                    LOGIN_SESSIONS.insert(sender_id, next);
                    CONNECT_FLOWS.insert(sender_id, (ConnectStep::Await2fa, Instant::now()));
                    let c = cancel_card(
                        ctx,
                        format!(
                            "{} <b>2FA Password Required</b>\n<blockquote>{} Send your Telegram cloud password to finish signing in. (It will be auto-deleted.)</blockquote>",
                            ctx.icon("LOCK"),
                            ctx.icon("SHIELD")
                        ),
                    );
                    let _ = bot_api.send_card(chat_id, None, &c).await;
                }
                Ok((
                    None,
                    StepResult::Done {
                        pyrogram_v2_session, ..
                    },
                )) => {
                    CONNECT_FLOWS.remove(&sender_id);
                    finalize_assistant_session(
                        bot_api,
                        state,
                        chat_id,
                        sender_id,
                        &pyrogram_v2_session,
                        ctx,
                    )
                    .await;
                }
                Err(e) => {
                    CONNECT_FLOWS.remove(&sender_id);
                    bot_api
                        .send_text(
                            chat_id,
                            None,
                            &format!(
                                "{} OTP verification failed: <code>{}</code>\nTap <b>Connect</b> to try again.",
                                ctx.icon("CLOSE"),
                                escape_html(&e.to_string())
                            ),
                            ctx,
                        )
                        .await;
                }
            }
        }
        ConnectStep::Await2fa => {
            bot_api.delete_message(chat_id, msg_id).await;
            let Some((_, ls)) = LOGIN_SESSIONS.remove(&sender_id) else {
                clear_connect_flow(sender_id).await;
                bot_api
                    .send_text(chat_id, None, &format!("{} 2FA session expired. Tap Connect again.", ctx.icon("WARN")), ctx)
                    .await;
                return;
            };
            match submit_2fa(ls, text).await {
                Ok(StepResult::Done {
                    pyrogram_v2_session, ..
                }) => {
                    CONNECT_FLOWS.remove(&sender_id);
                    finalize_assistant_session(
                        bot_api,
                        state,
                        chat_id,
                        sender_id,
                        &pyrogram_v2_session,
                        ctx,
                    )
                    .await;
                }
                Ok(StepResult::Need2fa { next }) => {
                    LOGIN_SESSIONS.insert(sender_id, next);
                    let c = cancel_card(
                        ctx,
                        format!("{} 2FA password required. Try again or tap Cancel.", ctx.icon("WARN")),
                    );
                    let _ = bot_api.send_card(chat_id, None, &c).await;
                }
                Err(e) => {
                    CONNECT_FLOWS.remove(&sender_id);
                    bot_api
                        .send_text(
                            chat_id,
                            None,
                            &format!(
                                "{} 2FA verification failed: <code>{}</code>\nTap <b>Connect</b> to try again.",
                                ctx.icon("CLOSE"),
                                escape_html(&e.to_string())
                            ),
                            ctx,
                        )
                        .await;
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn stream_message_media(
    bot_client: &ferogram::Client,
    bot_api: &BotApi,
    state: &AppState,
    media_msg: &ferogram::update::IncomingMessage,
    reply_chat_id: i64,
    sender_id: i64,
    reply_msg_id: i32,
    explicit_target: Option<i64>,
    ctx: EmojiCtx,
) {
    let target = match explicit_target {
        Some(t) => t,
        None if reply_chat_id < 0 => reply_chat_id,
        None => match state.db.primary_target().await.ok().flatten() {
            Some(t) => t,
            None => {
                bot_api
                    .send_text(
                        reply_chat_id,
                        Some(reply_msg_id),
                        &format!(
                            "{} No active target VC set.\nJoin one first with <code>/join &lt;chat_id&gt;</code>, then reply with <code>/play</code>.",
                            ctx.icon("WARN")
                        ),
                        ctx,
                    )
                    .await;
                return;
            }
        },
    };
    if state.pool.online_count() == 0 {
        let card = RichCard {
            html: format!(
                "{} No assistant is connected yet. Tap <b>Connect</b> to add one first.",
                ctx.icon("WARN")
            ),
            buttons: vec![vec![RichButton::cb_styled(
                ctx,
                Some("KEY"),
                "Connect",
                "panel:connect",
                Some(BtnStyle::Success),
            )]],
            premium_used: ctx.premium,
        };
        let _ = bot_api.send_card(reply_chat_id, Some(reply_msg_id), &card).await;
        return;
    }

    let Some(is_video) = is_playable_media(media_msg) else {
        bot_api
            .send_text(
                reply_chat_id,
                Some(reply_msg_id),
                &format!(
                    "{} Reply to a voice note, audio file, or video with <code>/play</code>.",
                    ctx.icon("INFO")
                ),
                ctx,
            )
            .await;
        return;
    };
    let Some(media) = media_msg.media() else {
        return;
    };
    let ext = if is_video { "mp4" } else { "ogg" };
    let dest = PathBuf::from(&state.cfg.recordings_dir)
        .join(format!("play_{sender_id}_{}.{ext}", media_msg.id()));
    if let Some(parent) = dest.parent() {
        let _ = tokio::fs::create_dir_all(parent).await;
    }
    if let Err(e) = bot_client
        .download_media(media, ferogram::media::MediaQuality::Highest, &dest, None)
        .await
    {
        bot_api
            .send_text(
                reply_chat_id,
                Some(reply_msg_id),
                &format!(
                    "{} Download failed: <code>{}</code>",
                    ctx.icon("CLOSE"),
                    escape_html(&e.to_string())
                ),
                ctx,
            )
            .await;
        return;
    }

    let settings = state.db.settings().await;
    let dsp = state.db.dsp().await;
    let loop_on = settings.call.loop_enabled;
    match state.voice.play_file(target, &dest, &dsp, is_video, loop_on).await {
        Ok(n) => {
            bot_api
                .send_text(
                    reply_chat_id,
                    Some(reply_msg_id),
                    &format!(
                        "{} Streaming in <code>{target}</code> via <b>{n}</b> assistant(s)\n<blockquote>{} <b>DSP:</b> <code>{}</code> · <b>Loop:</b> <code>{}</code></blockquote>",
                        ctx.icon("CHECK"),
                        ctx.icon("SLIDERS"),
                        dsp.profile_name(),
                        if loop_on { "ON" } else { "OFF" }
                    ),
                    ctx,
                )
                .await;
        }
        Err(e) => {
            let err_str = e.to_string();
            let guide = format_stream_error_guide(ctx, target, &err_str);
            let card = RichCard {
                html: guide,
                buttons: vec![vec![
                    RichButton::cb_styled(ctx, Some("INFO"), "How to Setup", "panel:help", Some(BtnStyle::Primary)),
                    RichButton::cb_styled(ctx, Some("KEY"), "Assistants", "panel:userbots", None),
                ]],
                premium_used: ctx.premium,
            };
            let _ = bot_api.send_card(reply_chat_id, Some(reply_msg_id), &card).await;
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn dispatch_command(
    bot_client: &ferogram::Client,
    bot_api: &BotApi,
    state: &AppState,
    raw_msg: &ferogram::update::IncomingMessage,
    chat_id: i64,
    sender_id: i64,
    msg_id: i32,
    is_private: bool,
    user_premium: bool,
    user_name: &str,
    ctx: EmojiCtx,
    cmd: &str,
    args: &str,
) {
    info!("CMD chat={chat_id} user={sender_id} premium={user_premium} cmd=/{cmd}");
    match cmd {
        "start" => {
            let s = state.db.settings().await;
            let card = build_start_card(
                ctx,
                &state.cfg.bot_name,
                &state.cfg.bot_version,
                user_name,
                s.mode,
                s.emoji_mode,
                state.pool.online_count(),
                &state.cfg.support_url,
                &state.cfg.source_url,
            );
            if let Err(e) = bot_api.send_card(chat_id, Some(msg_id), &card).await {
                warn!("/start send failed: {e}");
            }
        }
        "help" => {
            let _ = bot_api.send_card(chat_id, Some(msg_id), &build_help_card(ctx)).await;
        }
        "cancel" => {
            clear_connect_flow(sender_id).await;
            bot_api
                .send_text(chat_id, Some(msg_id), &format!("{} Active flow cancelled.", ctx.icon("CHECK")), ctx)
                .await;
        }
        "connect" => {
            if !require_perm(bot_api, state, chat_id, sender_id, msg_id, Perm::Connect, ctx).await {
                return;
            }
            if !is_private {
                bot_api
                    .send_text(chat_id, Some(msg_id), &format!("{} Please use <code>/connect</code> in private DM.", ctx.icon("SHIELD")), ctx)
                    .await;
                return;
            }
            let _ = bot_api.send_card(chat_id, Some(msg_id), &build_connect_card(ctx)).await;
        }
        "ping" | "stats" => {
            let card = build_live_ping(bot_client, state, ctx).await;
            let _ = bot_api.send_card(chat_id, Some(msg_id), &card).await;
        }
        "id" => {
            let badge = if user_premium { "Premium" } else { "Standard" };
            bot_api
                .send_text(
                    chat_id,
                    Some(msg_id),
                    &format!(
                        "{} <b>Identity</b>\n<blockquote>{} <b>User ID:</b> <code>{sender_id}</code> ({badge})\n{} <b>Chat ID:</b> <code>{chat_id}</code>\n{} <b>Display:</b> <code>{}</code></blockquote>",
                        ctx.icon("USER"),
                        ctx.icon("DOT_WHITE"),
                        ctx.icon("CHAT"),
                        ctx.icon("SPARKLES"),
                        if ctx.premium { "Custom Emoji" } else { "Unicode" }
                    ),
                    ctx,
                )
                .await;
        }
        "config" | "settings" => {
            if !require_perm(bot_api, state, chat_id, sender_id, msg_id, Perm::Settings, ctx).await {
                return;
            }
            let card = build_live_config(state, ctx).await;
            let _ = bot_api.send_card(chat_id, Some(msg_id), &card).await;
        }
        "dsp" => {
            if !require_perm(bot_api, state, chat_id, sender_id, msg_id, Perm::Dsp, ctx).await {
                return;
            }
            let dsp = state.db.dsp().await;
            let _ = bot_api.send_card(chat_id, Some(msg_id), &build_dsp_card(ctx, &dsp)).await;
        }
        "vol" | "volume" => {
            if !require_perm(bot_api, state, chat_id, sender_id, msg_id, Perm::Dsp, ctx).await {
                return;
            }
            let Ok(v) = args.trim().parse::<f32>() else {
                bot_api
                    .send_text(chat_id, Some(msg_id), &format!("{} Usage: <code>/vol &lt;0.1-100&gt;</code>", ctx.icon("INFO")), ctx)
                    .await;
                return;
            };
            let dsp = state.db.update_dsp(|d| d.volume = v).await.unwrap_or_default();
            spawn_dsp_reapply(state, dsp.clone());
            bot_api
                .send_text(
                    chat_id,
                    Some(msg_id),
                    &format!("{} Volume set to <code>{:.1}x</code> (<b>{}</b>)", ctx.icon("VOLUME_UP"), dsp.volume, dsp.profile_name()),
                    ctx,
                )
                .await;
        }
        "bass" => {
            if !require_perm(bot_api, state, chat_id, sender_id, msg_id, Perm::Dsp, ctx).await {
                return;
            }
            let Ok(b) = args.trim().parse::<i32>() else {
                bot_api
                    .send_text(chat_id, Some(msg_id), &format!("{} Usage: <code>/bass &lt;0-40&gt;</code>", ctx.icon("INFO")), ctx)
                    .await;
                return;
            };
            let dsp = state.db.update_dsp(|d| d.bass = b).await.unwrap_or_default();
            spawn_dsp_reapply(state, dsp.clone());
            bot_api
                .send_text(
                    chat_id,
                    Some(msg_id),
                    &format!("{} Bass EQ set to <code>+{} dB</code> (<b>{}</b>)", ctx.icon("FIRE"), dsp.bass, dsp.profile_name()),
                    ctx,
                )
                .await;
        }
        "pitch" => {
            if !require_perm(bot_api, state, chat_id, sender_id, msg_id, Perm::Dsp, ctx).await {
                return;
            }
            let p = PitchMode::parse(args);
            let dsp = state.db.update_dsp(|d| d.pitch = p).await.unwrap_or_default();
            spawn_dsp_reapply(state, dsp.clone());
            bot_api
                .send_text(
                    chat_id,
                    Some(msg_id),
                    &format!("{} Pitch set to <code>{}</code>", ctx.icon("MIC"), dsp.pitch.label()),
                    ctx,
                )
                .await;
        }
        "fx" => {
            if !require_perm(bot_api, state, chat_id, sender_id, msg_id, Perm::Dsp, ctx).await {
                return;
            }
            let Some(fx) = FxMode::parse(args) else {
                bot_api
                    .send_text(
                        chat_id,
                        Some(msg_id),
                        &format!(
                            "{} Usage: <code>/fx none|warzone|subquake|overdrive|cursed|stadium|siren</code>",
                            ctx.icon("INFO")
                        ),
                        ctx,
                    )
                    .await;
                return;
            };
            let dsp = state.db.update_dsp(|d| d.fx = fx).await.unwrap_or_default();
            spawn_dsp_reapply(state, dsp.clone());
            let _ = bot_api.send_card(chat_id, Some(msg_id), &build_dsp_card(ctx, &dsp)).await;
        }
        "preset" => {
            if !require_perm(bot_api, state, chat_id, sender_id, msg_id, Perm::Dsp, ctx).await {
                return;
            }
            let Some(preset) = DspSettings::from_preset(args) else {
                bot_api
                    .send_text(
                        chat_id,
                        Some(msg_id),
                        &format!(
                            "{} Usage: <code>/preset clean|bass|max|war|quake|cursed|drive|arena|siren|deep|high</code>",
                            ctx.icon("INFO")
                        ),
                        ctx,
                    )
                    .await;
                return;
            };
            let dsp = state.db.update_dsp(|d| *d = preset).await.unwrap_or_default();
            spawn_dsp_reapply(state, dsp.clone());
            let _ = bot_api.send_card(chat_id, Some(msg_id), &build_dsp_card(ctx, &dsp)).await;
        }
        "loop" => {
            if !require_perm(bot_api, state, chat_id, sender_id, msg_id, Perm::Voice, ctx).await {
                return;
            }
            let on = match args.trim().to_ascii_lowercase().as_str() {
                "on" | "1" | "true" | "enable" => true,
                "off" | "0" | "false" | "disable" => false,
                _ => !state.db.settings().await.call.loop_enabled,
            };
            let _ = state.db.update_call(|c| c.loop_enabled = on).await;
            state.voice.set_active_loop(on);
            bot_api
                .send_text(
                    chat_id,
                    Some(msg_id),
                    &format!("{} Auto-loop is now <b>{}</b>.", ctx.icon("LOOP"), if on { "ON" } else { "OFF" }),
                    ctx,
                )
                .await;
        }
        "emoji" => {
            if !require_perm(bot_api, state, chat_id, sender_id, msg_id, Perm::Settings, ctx).await {
                return;
            }
            let arg = args.trim();
            if arg.is_empty() {
                let s = state.db.settings().await;
                bot_api
                    .send_text(
                        chat_id,
                        Some(msg_id),
                        &format!(
                            "{} <b>Display Mode:</b> <code>{}</code>\nUsage: <code>/emoji auto|premium|standard</code>",
                            ctx.icon("DIAMOND"),
                            s.emoji_mode.label()
                        ),
                        ctx,
                    )
                    .await;
                return;
            }
            let new_mode = EmojiMode::parse(arg);
            let _ = state.db.set_emoji_mode(new_mode).await;
            let new_ctx = EmojiCtx::new(new_mode.should_use_premium(user_premium));
            bot_api
                .send_text(
                    chat_id,
                    Some(msg_id),
                    &format!("{} Display mode set to <b>{}</b>.", new_ctx.icon("CHECK"), new_mode.label()),
                    new_ctx,
                )
                .await;
        }
        "dm" => {
            if !require_perm(bot_api, state, chat_id, sender_id, msg_id, Perm::Voice, ctx).await {
                return;
            }
            let _ = state.db.set_mode(StreamMode::Dm).await;
            bot_api
                .send_text(
                    chat_id,
                    Some(msg_id),
                    &format!("{} Switched to <b>DM Mode</b> — send a voice/audio note in DM.", ctx.icon("MIC")),
                    ctx,
                )
                .await;
        }
        "auto" => {
            if !require_perm(bot_api, state, chat_id, sender_id, msg_id, Perm::Voice, ctx).await {
                return;
            }
            let _ = state.db.set_mode(StreamMode::Auto).await;
            bot_api
                .send_text(
                    chat_id,
                    Some(msg_id),
                    &format!("{} Switched to <b>Auto Mode</b>.", ctx.icon("LOOP")),
                    ctx,
                )
                .await;
        }
        "gcjoin" | "joinlink" => {
            if !require_perm(bot_api, state, chat_id, sender_id, msg_id, Perm::Voice, ctx).await {
                return;
            }
            let link = args.trim();
            if link.is_empty() {
                bot_api
                    .send_text(
                        chat_id,
                        Some(msg_id),
                        &format!(
                            "{} <b>Usage:</b> <code>/gcjoin &lt;link or @username&gt;</code>\n\
                             <blockquote>• Private: <code>/gcjoin https://t.me/+InviteHash</code>\n\
                             • Legacy: <code>/gcjoin https://t.me/joinchat/Hash</code>\n\
                             • Public: <code>/gcjoin @groupusername</code>\n\n\
                             <i>Connects all assistants to the group &amp; caches access hash automatically.</i></blockquote>",
                            ctx.icon("INFO")
                        ),
                        ctx,
                    )
                    .await;
                return;
            }
            match state.voice.join_group_link(link).await {
                Ok(rep) => {
                    if let Some(cid) = rep.chat_id {
                        let title = rep.title.as_deref().unwrap_or("");
                        let _ = state.db.upsert_target(cid, title).await;
                    }
                    let head_icon = if rep.joined > 0 || rep.already > 0 {
                        ctx.icon("CHECK")
                    } else if rep.requested > 0 {
                        ctx.icon("TIMER")
                    } else {
                        ctx.icon("WARN")
                    };
                    let title_line = match (&rep.title, rep.chat_id) {
                        (Some(t), Some(cid)) => format!(
                            "\n<b>Group:</b> {} (<code>{cid}</code>)",
                            escape_html(t)
                        ),
                        (None, Some(cid)) => format!("\n<b>Group ID:</b> <code>{cid}</code>"),
                        _ => String::new(),
                    };
                    let mut lines = vec![format!(
                        "{head_icon} <b>Assistant Group Join</b>{title_line}\n\
                         <blockquote>Joined: <code>{}</code> · Already in: <code>{}</code> · Requested: <code>{}</code>",
                        rep.joined, rep.already, rep.requested
                    )];
                    if !rep.failed.is_empty() {
                        lines.push(format!(
                            "Failed: <code>{}</code>",
                            escape_html(&rep.failed.join(" | "))
                        ));
                    }
                    let hint = if let Some(cid) = rep.chat_id {
                        format!(
                            "</blockquote>\n<i>Next: Start VC, then run <code>/join {cid}</code> or <code>/settarget {cid}</code></i>"
                        )
                    } else if rep.requested > 0 {
                        "</blockquote>\n<i>Join request sent — approve the assistant in the group, then run <code>/join</code>.</i>".to_string()
                    } else {
                        "</blockquote>".to_string()
                    };
                    let html = format!("{}{hint}", lines.join("\n"));
                    let mut btns = Vec::new();
                    if let Some(cid) = rep.chat_id {
                        btns.push(vec![
                            RichButton::cb_styled(
                                ctx,
                                Some("PLAY"),
                                "Join VC",
                                format!("tgt:join:{cid}"),
                                Some(BtnStyle::Success),
                            ),
                            RichButton::cb_styled(
                                ctx,
                                Some("BROADCAST"),
                                "Targets",
                                "panel:targets",
                                Some(BtnStyle::Primary),
                            ),
                        ]);
                    } else {
                        btns.push(vec![RichButton::cb_styled(
                            ctx,
                            Some("USERS"),
                            "Assistants",
                            "panel:userbots",
                            Some(BtnStyle::Primary),
                        )]);
                    }
                    let _ = bot_api
                        .send_card(
                            chat_id,
                            Some(msg_id),
                            &RichCard {
                                html,
                                buttons: btns,
                                premium_used: ctx.premium,
                            },
                        )
                        .await;
                }
                Err(e) => {
                    bot_api
                        .send_text(
                            chat_id,
                            Some(msg_id),
                            &format!(
                                "{} <b>Group Join Failed:</b> <code>{}</code>",
                                ctx.icon("CLOSE"),
                                escape_html(&e.to_string())
                            ),
                            ctx,
                        )
                        .await;
                }
            }
        }
        "join" => {
            if !require_perm(bot_api, state, chat_id, sender_id, msg_id, Perm::Voice, ctx).await {
                return;
            }
            let target: i64 = args.trim().parse().unwrap_or(chat_id);
            let _ = state.db.upsert_target(target, "").await;
            match state.voice.join_chat(target).await {
                Ok(n) => {
                    bot_api
                        .send_text(
                            chat_id,
                            Some(msg_id),
                            &format!("{} Joined VC <code>{target}</code> with <b>{n}</b> assistant(s).", ctx.icon("CHECK")),
                            ctx,
                        )
                        .await;
                }
                Err(e) => {
                    let guide = format_stream_error_guide(ctx, target, &e.to_string());
                    let _ = bot_api
                        .send_card(
                            chat_id,
                            Some(msg_id),
                            &RichCard {
                                html: guide,
                                buttons: vec![vec![RichButton::cb_styled(
                                    ctx,
                                    Some("USERS"),
                                    "Assistants",
                                    "panel:userbots",
                                    Some(BtnStyle::Primary),
                                )]],
                                premium_used: ctx.premium,
                            },
                        )
                        .await;
                }
            }
        }
        "leave" => {
            if !require_perm(bot_api, state, chat_id, sender_id, msg_id, Perm::Voice, ctx).await {
                return;
            }
            let target: i64 = args.trim().parse().unwrap_or(chat_id);
            let n = state.voice.leave_chat(target).await;
            bot_api
                .send_text(
                    chat_id,
                    Some(msg_id),
                    &format!("{} Disconnected <b>{n}</b> active stream(s) from <code>{target}</code>.", ctx.icon("STOP")),
                    ctx,
                )
                .await;
        }
        "stop" => {
            if !require_perm(bot_api, state, chat_id, sender_id, msg_id, Perm::Voice, ctx).await {
                return;
            }
            let n = state.voice.stop_all(None).await;
            bot_api
                .send_text(
                    chat_id,
                    Some(msg_id),
                    &format!("{} Stopped <b>{n}</b> active stream(s) &amp; cleaned temp files.", ctx.icon("STOP")),
                    ctx,
                )
                .await;
        }
        "targets" => {
            if !require_perm(bot_api, state, chat_id, sender_id, msg_id, Perm::Targets, ctx).await {
                return;
            }
            let card = build_targets_card(ctx, &state.db.list_targets().await);
            let _ = bot_api.send_card(chat_id, Some(msg_id), &card).await;
        }
        "settarget" | "target" => {
            if !require_perm(bot_api, state, chat_id, sender_id, msg_id, Perm::Targets, ctx).await {
                return;
            }
            let target: i64 = match args.trim().parse::<i64>() {
                Ok(id) => id,
                Err(_) if !is_private => chat_id,
                Err(_) => {
                    bot_api
                        .send_text(
                            chat_id,
                            Some(msg_id),
                            &format!(
                                "{} Usage: <code>/settarget -1001234567890</code>\n<i>(Or run <code>/settarget</code> inside your target group!)</i>",
                                ctx.icon("INFO")
                            ),
                            ctx,
                        )
                        .await;
                    return;
                }
            };
            let _ = state.db.upsert_target(target, "").await;
            bot_api
                .send_text(
                    chat_id,
                    Some(msg_id),
                    &format!(
                        "{} Target VC set to <code>{target}</code>.\n<blockquote>1. Make sure both bot &amp; assistant are in that group.\n2. Start the Voice Chat in that group.\n3. Send a voice note or reply <code>/play</code> here!</blockquote>",
                        ctx.icon("CHECK")
                    ),
                    ctx,
                )
                .await;
        }
        "userbots" => {
            if !require_perm(bot_api, state, chat_id, sender_id, msg_id, Perm::Connect, ctx).await {
                return;
            }
            let card = build_userbots_card(ctx, &state.pool.list_summary());
            let _ = bot_api.send_card(chat_id, Some(msg_id), &card).await;
        }
        "sudoperms" => {
            if !state.is_owner(sender_id).await {
                bot_api
                    .send_text(chat_id, Some(msg_id), &format!("{} Owner only.", ctx.icon("LOCK")), ctx)
                    .await;
                return;
            }
            let perms = state.db.sudo_perms().await;
            let count = state.db.sudo_list().await.len();
            let _ = bot_api
                .send_card(chat_id, Some(msg_id), &build_sudo_perms_card(ctx, &perms, count))
                .await;
        }
        "addub" => {
            if !require_perm(bot_api, state, chat_id, sender_id, msg_id, Perm::Connect, ctx).await {
                return;
            }
            if !is_private {
                bot_api.delete_message(chat_id, msg_id).await;
                bot_api
                    .send_text(chat_id, None, &format!("{} Use <code>/addub</code> only in private DM for security.", ctx.icon("SHIELD")), ctx)
                    .await;
                return;
            }
            let sess = args.trim();
            if sess.is_empty() {
                bot_api
                    .send_text(chat_id, Some(msg_id), &format!("{} Usage: <code>/addub &lt;pyrogram_v2_session&gt;</code> or use <code>/connect</code>.", ctx.icon("INFO")), ctx)
                    .await;
                return;
            }
            bot_api.delete_message(chat_id, msg_id).await;
            finalize_assistant_session(bot_api, state, chat_id, sender_id, sess, ctx).await;
        }
        "delub" => {
            if !require_perm(bot_api, state, chat_id, sender_id, msg_id, Perm::Connect, ctx).await {
                return;
            }
            let Ok(idx) = args.trim().parse::<usize>() else {
                bot_api
                    .send_text(chat_id, Some(msg_id), &format!("{} Usage: <code>/delub &lt;index&gt;</code>", ctx.icon("INFO")), ctx)
                    .await;
                return;
            };
            state.voice.purge_assistant(idx).await;
            match state.pool.logout_index(idx).await {
                Some(sess) => {
                    let _ = state.db.delete_userbot_by_session(&sess).await;
                    bot_api
                        .send_text(chat_id, Some(msg_id), &format!("{} Assistant <b>#{idx}</b> logged out &amp; removed.", ctx.icon("TRASH")), ctx)
                        .await;
                }
                None => {
                    bot_api
                        .send_text(chat_id, Some(msg_id), &format!("{} Assistant <code>#{idx}</code> not found.", ctx.icon("WARN")), ctx)
                        .await;
                }
            }
        }
        "addsudo" => {
            if !state.is_owner(sender_id).await {
                bot_api
                    .send_text(chat_id, Some(msg_id), &format!("{} Owner only.", ctx.icon("LOCK")), ctx)
                    .await;
                return;
            }
            let Ok(target_uid) = args.trim().parse::<i64>() else {
                bot_api
                    .send_text(chat_id, Some(msg_id), &format!("{} Usage: <code>/addsudo &lt;user_id&gt;</code>", ctx.icon("INFO")), ctx)
                    .await;
                return;
            };
            let _ = state.db.add_sudo(target_uid, sender_id).await;
            bot_api
                .send_text(chat_id, Some(msg_id), &format!("{} Added <code>{target_uid}</code> to sudo list.", ctx.icon("CHECK")), ctx)
                .await;
        }
        "delsudo" => {
            if !state.is_owner(sender_id).await {
                bot_api
                    .send_text(chat_id, Some(msg_id), &format!("{} Owner only.", ctx.icon("LOCK")), ctx)
                    .await;
                return;
            }
            let Ok(target_uid) = args.trim().parse::<i64>() else {
                bot_api
                    .send_text(chat_id, Some(msg_id), &format!("{} Usage: <code>/delsudo &lt;user_id&gt;</code>", ctx.icon("INFO")), ctx)
                    .await;
                return;
            };
            let _ = state.db.remove_sudo(target_uid).await;
            bot_api
                .send_text(chat_id, Some(msg_id), &format!("{} Removed <code>{target_uid}</code> from sudo list.", ctx.icon("TRASH")), ctx)
                .await;
        }
        "play" => {
            if !require_perm(bot_api, state, chat_id, sender_id, msg_id, Perm::Voice, ctx).await {
                return;
            }
            let explicit_target: Option<i64> = args.trim().parse().ok();
            let target_msg = if is_playable_media(raw_msg).is_some() {
                Some(raw_msg.clone())
            } else if raw_msg.reply_to_message_id().is_some() {
                raw_msg.get_reply_with(bot_client).await.ok().flatten()
            } else {
                None
            };
            let Some(media_msg) = target_msg.filter(|m| is_playable_media(m).is_some()) else {
                bot_api
                    .send_text(
                        chat_id,
                        Some(msg_id),
                        &format!(
                            "{} Reply to a voice note, audio file, or video with <code>/play</code>.\n<i>(Optional: <code>/play &lt;chat_id&gt;</code>)</i>",
                            ctx.icon("INFO")
                        ),
                        ctx,
                    )
                    .await;
                return;
            };
            stream_message_media(
                bot_client,
                bot_api,
                state,
                &media_msg,
                chat_id,
                sender_id,
                msg_id,
                explicit_target,
                ctx,
            )
            .await;
        }
        "sudo" => {
            if !state.is_owner(sender_id).await {
                bot_api
                    .send_text(chat_id, Some(msg_id), &format!("{} Owner only.", ctx.icon("LOCK")), ctx)
                    .await;
                return;
            }
            let list = state.db.sudo_list().await;
            let perms = state.db.sudo_perms().await;
            let body = if list.is_empty() {
                "<i>No sudo users added yet.</i>".to_string()
            } else {
                list.iter()
                    .enumerate()
                    .map(|(i, id)| format!("{}. <code>{id}</code>", i + 1))
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            let card = RichCard {
                html: format!(
                    "{} <b>Sudo Manager</b>\n\n<blockquote>{body}</blockquote>\n<blockquote>{} <b>Permissions Enabled:</b> <code>{}/5</code>\n\
                     {} <code>/addsudo &lt;user_id&gt;</code> · <code>/delsudo &lt;user_id&gt;</code>\n\
                     {} <code>/sudolist</code> · <code>/sudoperms</code></blockquote>",
                    ctx.icon("CROWN"),
                    ctx.icon("SHIELD"),
                    perms.enabled_count(),
                    ctx.icon("PLUS"),
                    ctx.icon("SETTINGS"),
                ),
                buttons: vec![vec![
                    RichButton::cb_styled(ctx, Some("SHIELD"), "Sudo Access", "panel:sudo_perms", Some(BtnStyle::Primary)),
                    RichButton::cb_styled(ctx, Some("BACK"), "Control Panel", "panel:home", None),
                ]],
                premium_used: ctx.premium,
            };
            let _ = bot_api.send_card(chat_id, Some(msg_id), &card).await;
        }
        "sudolist" => {
            if !state.is_owner(sender_id).await {
                bot_api
                    .send_text(chat_id, Some(msg_id), &format!("{} Owner only.", ctx.icon("LOCK")), ctx)
                    .await;
                return;
            }
            let list = state.db.sudo_list().await;
            let body = if list.is_empty() {
                "<i>No sudo users added yet.</i>".to_string()
            } else {
                list.iter()
                    .enumerate()
                    .map(|(i, id)| format!("{}. <code>{id}</code>", i + 1))
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            bot_api
                .send_text(
                    chat_id,
                    Some(msg_id),
                    &format!("{} <b>Sudo List</b> ({})\n<blockquote>{body}</blockquote>", ctx.icon("CROWN"), list.len()),
                    ctx,
                )
                .await;
        }
        other => {
            if is_private {
                let card = RichCard {
                    html: format!(
                        "{} Unknown command <code>/{}</code>.\nUse <code>/help</code> or tap below to see available commands.",
                        ctx.icon("INFO"),
                        escape_html(other)
                    ),
                    buttons: vec![vec![
                        RichButton::cb_styled(ctx, Some("INFO"), "Commands", "panel:help", Some(BtnStyle::Primary)),
                        RichButton::cb_styled(ctx, Some("SETTINGS"), "Control Panel", "panel:home", None),
                    ]],
                    premium_used: ctx.premium,
                };
                let _ = bot_api.send_card(chat_id, Some(msg_id), &card).await;
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn handle_callback(
    bot_client: Arc<ferogram::Client>,
    bot_api: BotApi,
    state: Arc<AppState>,
    query_id: i64,
    chat_id: i64,
    message_id: i32,
    user_id: i64,
    data: String,
) {
    let (user_premium, _) = resolve_user_meta(&bot_client, user_id).await;
    let ctx = emoji_ctx_for(&state, user_premium).await;

    if data == "panel:close" {
        bot_api.answer_callback(query_id, None, false).await;
        bot_api.delete_message(chat_id, message_id).await;
        return;
    }
    if data == "panel:start" {
        let s = state.db.settings().await;
        let (_, user_name) = resolve_user_meta(&bot_client, user_id).await;
        let card = build_start_card(
            ctx,
            &state.cfg.bot_name,
            &state.cfg.bot_version,
            &user_name,
            s.mode,
            s.emoji_mode,
            state.pool.online_count(),
            &state.cfg.support_url,
            &state.cfg.source_url,
        );
        bot_api.answer_callback(query_id, None, false).await;
        let _ = bot_api.edit_card(chat_id, message_id, &card).await;
        return;
    }
    if data == "panel:help" {
        bot_api.answer_callback(query_id, None, false).await;
        let _ = bot_api.edit_card(chat_id, message_id, &build_help_card(ctx)).await;
        return;
    }
    if data == "panel:ping" {
        bot_api.answer_callback(query_id, None, false).await;
        let card = build_live_ping(&bot_client, &state, ctx).await;
        let _ = bot_api.edit_card(chat_id, message_id, &card).await;
        return;
    }

    // Target Chats panel & quick actions.
    if data == "panel:targets" || data.starts_with("tgt:") {
        let needed = if data.starts_with("tgt:join:") || data.starts_with("tgt:leave:") {
            Perm::Voice
        } else {
            Perm::Targets
        };
        if !state.has_perm(user_id, needed).await {
            bot_api.answer_callback(query_id, Some("Permission disabled for sudo users."), true).await;
            return;
        }
        if data == "panel:targets" {
            let card = build_targets_card(ctx, &state.db.list_targets().await);
            bot_api.answer_callback(query_id, None, false).await;
            let _ = bot_api.edit_card(chat_id, message_id, &card).await;
            return;
        }
        if data == "tgt:add" {
            if chat_id != user_id {
                bot_api.answer_callback(query_id, Some("Open bot DM to add target."), true).await;
                return;
            }
            CONNECT_FLOWS.insert(user_id, (ConnectStep::AwaitTargetId, Instant::now()));
            bot_api.answer_callback(query_id, None, false).await;
            let c = cancel_card(
                ctx,
                format!(
                    "{} <b>Add Target Voice Chat</b>\n<blockquote>{} Send the group chat ID (e.g. <code>-1001234567890</code>).\n<i>Tip: You can also run <code>/id</code> or <code>/settarget</code> inside the group!</i></blockquote>",
                    ctx.icon("PLUS"),
                    ctx.icon("BROADCAST")
                ),
            );
            let _ = bot_api.edit_card(chat_id, message_id, &c).await;
            return;
        }
        if let Some(cid_str) = data.strip_prefix("tgt:use:") {
            if let Ok(cid) = cid_str.parse::<i64>() {
                let _ = state.db.upsert_target(cid, "").await;
                bot_api.answer_callback(query_id, Some(&format!("Active: {cid}")), false).await;
                let card = build_targets_card(ctx, &state.db.list_targets().await);
                let _ = bot_api.edit_card(chat_id, message_id, &card).await;
            }
            return;
        }
        if let Some(cid_str) = data.strip_prefix("tgt:del:") {
            if let Ok(cid) = cid_str.parse::<i64>() {
                let _ = state.db.delete_target(cid).await;
                bot_api.answer_callback(query_id, Some("Target removed"), false).await;
                let card = build_targets_card(ctx, &state.db.list_targets().await);
                let _ = bot_api.edit_card(chat_id, message_id, &card).await;
            }
            return;
        }
        if let Some(cid_str) = data.strip_prefix("tgt:join:") {
            if let Ok(cid) = cid_str.parse::<i64>() {
                match state.voice.join_chat(cid).await {
                    Ok(n) => {
                        bot_api.answer_callback(query_id, Some(&format!("Joined ({n})")), false).await;
                    }
                    Err(e) => {
                        bot_api.answer_callback(query_id, Some("Join failed — check group"), true).await;
                        let guide = format_stream_error_guide(ctx, cid, &e.to_string());
                        bot_api.send_text(chat_id, None, &guide, ctx).await;
                    }
                }
                let card = build_targets_card(ctx, &state.db.list_targets().await);
                let _ = bot_api.edit_card(chat_id, message_id, &card).await;
            }
            return;
        }
        if let Some(cid_str) = data.strip_prefix("tgt:leave:") {
            if let Ok(cid) = cid_str.parse::<i64>() {
                let n = state.voice.leave_chat(cid).await;
                bot_api.answer_callback(query_id, Some(&format!("Left ({n})")), false).await;
                let card = build_targets_card(ctx, &state.db.list_targets().await);
                let _ = bot_api.edit_card(chat_id, message_id, &card).await;
            }
            return;
        }
    }

    // Owner-only Sudo Permissions panel & toggles.
    if data == "panel:sudo_perms" || data.starts_with("sp:") {
        if !state.is_owner(user_id).await {
            bot_api.answer_callback(query_id, Some("Owner only."), true).await;
            return;
        }
        let perms = match data.as_str() {
            "sp:toggle:voice" => state.db.update_sudo_perms(|p| p.voice = !p.voice).await.unwrap_or_default(),
            "sp:toggle:dsp" => state.db.update_sudo_perms(|p| p.dsp = !p.dsp).await.unwrap_or_default(),
            "sp:toggle:settings" => state.db.update_sudo_perms(|p| p.settings = !p.settings).await.unwrap_or_default(),
            "sp:toggle:targets" => state.db.update_sudo_perms(|p| p.targets = !p.targets).await.unwrap_or_default(),
            "sp:toggle:connect" => state.db.update_sudo_perms(|p| p.connect = !p.connect).await.unwrap_or_default(),
            "sp:all:on" => state.db.update_sudo_perms(|p| p.set_all(true)).await.unwrap_or_default(),
            "sp:all:off" => state.db.update_sudo_perms(|p| p.set_all(false)).await.unwrap_or_default(),
            _ => state.db.sudo_perms().await,
        };
        let count = state.db.sudo_list().await.len();
        bot_api.answer_callback(query_id, Some(&format!("Enabled: {}/5", perms.enabled_count())), false).await;
        let _ = bot_api
            .edit_card(chat_id, message_id, &build_sudo_perms_card(ctx, &perms, count))
            .await;
        return;
    }

    // Connect & Logout flows (Owner or Sudo with Perm::Connect).
    if data == "panel:connect"
        || data.starts_with("connect:")
        || data.starts_with("ub:logout:")
    {
        if !state.has_perm(user_id, Perm::Connect).await {
            bot_api.answer_callback(query_id, Some("Connect permission disabled."), true).await;
            return;
        }
        if data == "panel:connect" {
            bot_api.answer_callback(query_id, None, false).await;
            let _ = bot_api.edit_card(chat_id, message_id, &build_connect_card(ctx)).await;
            return;
        }
        if data == "connect:cancel" {
            clear_connect_flow(user_id).await;
            bot_api.answer_callback(query_id, Some("Cancelled"), false).await;
            let _ = bot_api.edit_card(chat_id, message_id, &build_connect_card(ctx)).await;
            return;
        }
        if chat_id != user_id {
            bot_api
                .answer_callback(query_id, Some("Open bot DM to connect safely."), true)
                .await;
            return;
        }
        if data == "connect:manual" {
            CONNECT_FLOWS.insert(user_id, (ConnectStep::AwaitManualSession, Instant::now()));
            bot_api.answer_callback(query_id, None, false).await;
            let c = cancel_card(
                ctx,
                format!(
                    "{} <b>Add Manually</b>\n<blockquote>{} Send your Pyrogram v2 string session in this chat.\nYour message will be auto-deleted right after processing.</blockquote>",
                    ctx.icon("BOX"),
                    ctx.icon("KEY")
                ),
            );
            let _ = bot_api.edit_card(chat_id, message_id, &c).await;
            return;
        }
        if data == "connect:phone" {
            CONNECT_FLOWS.insert(user_id, (ConnectStep::AwaitPhone, Instant::now()));
            bot_api.answer_callback(query_id, None, false).await;
            let c = cancel_card(
                ctx,
                format!(
                    "{} <b>Add by Number</b>\n<blockquote>{} Send your phone number with country code (e.g. <code>+919876543210</code>).\nDirect native Telegram MTProto sign-in (with 2FA support).</blockquote>",
                    ctx.icon("SEND"),
                    ctx.icon("USER")
                ),
            );
            let _ = bot_api.edit_card(chat_id, message_id, &c).await;
            return;
        }
        if let Some(idx_str) = data.strip_prefix("ub:logout:") {
            if let Ok(idx) = idx_str.parse::<usize>() {
                state.voice.purge_assistant(idx).await;
                if let Some(sess) = state.pool.logout_index(idx).await {
                    let _ = state.db.delete_userbot_by_session(&sess).await;
                    bot_api
                        .answer_callback(query_id, Some(&format!("Assistant #{idx} logged out")), false)
                        .await;
                } else {
                    bot_api
                        .answer_callback(query_id, Some("Assistant not found"), true)
                        .await;
                }
                let card = build_userbots_card(ctx, &state.pool.list_summary());
                let _ = bot_api.edit_card(chat_id, message_id, &card).await;
            }
            return;
        }
    }

    let needed = if data.starts_with("dsp:") || data == "panel:dsp" {
        Perm::Dsp
    } else if data == "panel:userbots" {
        Perm::Connect
    } else if data.starts_with("set:mode:") || data == "audio:loop:toggle" {
        Perm::Voice
    } else {
        Perm::Settings
    };
    if !state.has_perm(user_id, needed).await {
        bot_api
            .answer_callback(query_id, Some("Permission disabled for sudo users."), true)
            .await;
        return;
    }

    match data.as_str() {
        "panel:home" => {
            let card = build_live_config(&state, ctx).await;
            bot_api.answer_callback(query_id, None, false).await;
            let _ = bot_api.edit_card(chat_id, message_id, &card).await;
        }
        "panel:dsp" => {
            let dsp = state.db.dsp().await;
            bot_api.answer_callback(query_id, None, false).await;
            let _ = bot_api.edit_card(chat_id, message_id, &build_dsp_card(ctx, &dsp)).await;
        }
        "panel:audio" => {
            let s = state.db.settings().await;
            bot_api.answer_callback(query_id, None, false).await;
            let _ = bot_api.edit_card(chat_id, message_id, &build_audio_card(ctx, &s.call)).await;
        }
        "panel:userbots" => {
            let card = build_userbots_card(ctx, &state.pool.list_summary());
            bot_api.answer_callback(query_id, None, false).await;
            let _ = bot_api.edit_card(chat_id, message_id, &card).await;
        }
        "set:mode:dm" => {
            let _ = state.db.set_mode(StreamMode::Dm).await;
            bot_api.answer_callback(query_id, Some("Mode: DM"), false).await;
            let card = build_live_config(&state, ctx).await;
            let _ = bot_api.edit_card(chat_id, message_id, &card).await;
        }
        "set:mode:auto" => {
            let _ = state.db.set_mode(StreamMode::Auto).await;
            bot_api.answer_callback(query_id, Some("Mode: Auto"), false).await;
            let card = build_live_config(&state, ctx).await;
            let _ = bot_api.edit_card(chat_id, message_id, &card).await;
        }
        "set:emoji:cycle" => {
            let next = state.db.settings().await.emoji_mode.next();
            let _ = state.db.set_emoji_mode(next).await;
            let updated_ctx = EmojiCtx::new(next.should_use_premium(user_premium));
            bot_api
                .answer_callback(query_id, Some(&format!("Display: {}", next.label())), false)
                .await;
            let card = build_live_config(&state, updated_ctx).await;
            let _ = bot_api.edit_card(chat_id, message_id, &card).await;
        }
        s if s.starts_with("dsp:preset:") => {
            let name = s.trim_start_matches("dsp:preset:");
            if let Some(p) = DspSettings::from_preset(name) {
                let dsp = state.db.update_dsp(|d| *d = p).await.unwrap_or_default();
                spawn_dsp_reapply(&state, dsp.clone());
                bot_api
                    .answer_callback(query_id, Some(&format!("Preset: {}", dsp.profile_name())), false)
                    .await;
                let _ = bot_api.edit_card(chat_id, message_id, &build_dsp_card(ctx, &dsp)).await;
            }
        }
        "dsp:vol:1" | "dsp:vol:3" | "dsp:vol:10" | "dsp:vol:25" => {
            let v: f32 = data.rsplit(':').next().and_then(|s| s.parse().ok()).unwrap_or(1.0);
            let dsp = state.db.update_dsp(|d| d.volume = v).await.unwrap_or_default();
            spawn_dsp_reapply(&state, dsp.clone());
            bot_api.answer_callback(query_id, Some(&format!("Volume: {v:.1}x")), false).await;
            let _ = bot_api.edit_card(chat_id, message_id, &build_dsp_card(ctx, &dsp)).await;
        }
        "dsp:bass:0" | "dsp:bass:15" | "dsp:bass:20" | "dsp:bass:30" | "dsp:bass:40" => {
            let b: i32 = data.rsplit(':').next().and_then(|s| s.parse().ok()).unwrap_or(0);
            let dsp = state.db.update_dsp(|d| d.bass = b).await.unwrap_or_default();
            spawn_dsp_reapply(&state, dsp.clone());
            bot_api.answer_callback(query_id, Some(&format!("Bass: +{b} dB")), false).await;
            let _ = bot_api.edit_card(chat_id, message_id, &build_dsp_card(ctx, &dsp)).await;
        }
        "dsp:toggle:comp" => {
            let dsp = state.db.update_dsp(|d| d.compressor = !d.compressor).await.unwrap_or_default();
            spawn_dsp_reapply(&state, dsp.clone());
            bot_api.answer_callback(query_id, Some("Compressor toggled"), false).await;
            let _ = bot_api.edit_card(chat_id, message_id, &build_dsp_card(ctx, &dsp)).await;
        }
        "dsp:toggle:lim" => {
            let dsp = state.db.update_dsp(|d| d.limiter = !d.limiter).await.unwrap_or_default();
            spawn_dsp_reapply(&state, dsp.clone());
            bot_api.answer_callback(query_id, Some("Limiter toggled"), false).await;
            let _ = bot_api.edit_card(chat_id, message_id, &build_dsp_card(ctx, &dsp)).await;
        }
        "dsp:toggle:echo" => {
            let dsp = state.db.update_dsp(|d| d.echo = !d.echo).await.unwrap_or_default();
            spawn_dsp_reapply(&state, dsp.clone());
            bot_api.answer_callback(query_id, Some("Echo toggled"), false).await;
            let _ = bot_api.edit_card(chat_id, message_id, &build_dsp_card(ctx, &dsp)).await;
        }
        "dsp:pitch:cycle" => {
            let dsp = state.db.update_dsp(|d| d.pitch = d.pitch.next()).await.unwrap_or_default();
            spawn_dsp_reapply(&state, dsp.clone());
            bot_api.answer_callback(query_id, Some(dsp.pitch.label()), false).await;
            let _ = bot_api.edit_card(chat_id, message_id, &build_dsp_card(ctx, &dsp)).await;
        }
        "dsp:fx:cycle" => {
            let dsp = state.db.update_dsp(|d| d.fx = d.fx.next()).await.unwrap_or_default();
            spawn_dsp_reapply(&state, dsp.clone());
            bot_api
                .answer_callback(query_id, Some(&format!("FX: {}", dsp.fx.label())), false)
                .await;
            let _ = bot_api.edit_card(chat_id, message_id, &build_dsp_card(ctx, &dsp)).await;
        }
        "dsp:reset" => {
            let dsp = state.db.reset_dsp().await.unwrap_or_default();
            spawn_dsp_reapply(&state, dsp.clone());
            bot_api.answer_callback(query_id, Some("DSP reset to clean"), false).await;
            let _ = bot_api.edit_card(chat_id, message_id, &build_dsp_card(ctx, &dsp)).await;
        }
        "audio:type:audio" | "audio:type:video" => {
            let st = data.rsplit(':').next().unwrap_or("audio").to_string();
            let call = state.db.update_call(|c| c.stream_type = st.clone()).await.unwrap_or_default();
            bot_api.answer_callback(query_id, Some(&format!("Stream: {st}")), false).await;
            let _ = bot_api.edit_card(chat_id, message_id, &build_audio_card(ctx, &call)).await;
        }
        "audio:qual:low" | "audio:qual:medium" | "audio:qual:high" => {
            let q = data.rsplit(':').next().unwrap_or("medium").to_string();
            let call = state.db.update_call(|c| c.quality = q.clone()).await.unwrap_or_default();
            bot_api.answer_callback(query_id, Some(&format!("Quality: {q}")), false).await;
            let _ = bot_api.edit_card(chat_id, message_id, &build_audio_card(ctx, &call)).await;
        }
        "audio:ns:toggle" => {
            let call = state
                .db
                .update_call(|c| c.noise_suppression = !c.noise_suppression)
                .await
                .unwrap_or_default();
            bot_api.answer_callback(query_id, Some("Noise suppression toggled"), false).await;
            let _ = bot_api.edit_card(chat_id, message_id, &build_audio_card(ctx, &call)).await;
        }
        "audio:loop:toggle" => {
            let call = state
                .db
                .update_call(|c| c.loop_enabled = !c.loop_enabled)
                .await
                .unwrap_or_default();
            state.voice.set_active_loop(call.loop_enabled);
            bot_api
                .answer_callback(
                    query_id,
                    Some(if call.loop_enabled { "Auto-loop ON" } else { "Auto-loop OFF" }),
                    false,
                )
                .await;
            let _ = bot_api.edit_card(chat_id, message_id, &build_audio_card(ctx, &call)).await;
        }
        _ => {
            bot_api.answer_callback(query_id, None, false).await;
        }
    }
}

async fn require_perm(
    bot_api: &BotApi,
    state: &AppState,
    chat_id: i64,
    sender_id: i64,
    msg_id: i32,
    perm: Perm,
    ctx: EmojiCtx,
) -> bool {
    if state.has_perm(sender_id, perm).await {
        return true;
    }
    let msg = if state.db.is_sudo(sender_id).await {
        format!("{} This permission is disabled for sudo users.", ctx.icon("LOCK"))
    } else {
        format!("{} Authorized users only.", ctx.icon("LOCK"))
    };
    bot_api.send_text(chat_id, Some(msg_id), &msg, ctx).await;
    false
}

async fn build_live_config(state: &AppState, ctx: EmojiCtx) -> RichCard {
    let s = state.db.settings().await;
    let dsp = state.db.dsp().await;
    let targets = state.db.target_count().await;
    build_config_card(
        ctx,
        s.mode,
        s.emoji_mode,
        &dsp,
        &s.call,
        state.pool.online_count(),
        targets,
    )
}

async fn build_live_ping(
    bot_client: &ferogram::Client,
    state: &AppState,
    ctx: EmojiCtx,
) -> RichCard {
    let t0 = Instant::now();
    let _ = tokio::time::timeout(
        Duration::from_secs(2),
        bot_client.invoke(&tl::functions::Ping { ping_id: 42 }),
    )
    .await;
    let bot_rtt = t0.elapsed().as_millis();
    let db_rtt = state.db.ping_ms().await;
    let targets = state.db.target_count().await;
    let sudo_count = state.db.sudo_list().await.len();
    let mut sys = System::new();
    let pid = Pid::from_u32(std::process::id());
    sys.refresh_processes(sysinfo::ProcessesToUpdate::Some(&[pid]), true);
    let mem_mb = sys
        .process(pid)
        .map(|p| p.memory() / (1024 * 1024))
        .unwrap_or(0);
    build_ping_card(
        ctx,
        bot_rtt,
        db_rtt,
        state.started_at.elapsed().as_secs(),
        state.pool.online_count(),
        state.voice.active_count(),
        targets,
        sudo_count,
        mem_mb,
    )
}

fn format_stream_error_guide(ctx: EmojiCtx, target: i64, raw: &str) -> String {
    let low = raw.to_ascii_lowercase();
    if low.contains("assistant_not_in_chat")
        || low.contains("stale access hash")
        || low.contains("channel_private")
        || low.contains("channel_invalid")
    {
        return format!(
            "{} <b>Assistant Not Found in Group</b>\n\
             <blockquote>Target: <code>{target}</code>\n\n\
             <b>Quick Fix — join assistant with:</b>\n\
             • <code>/gcjoin https://t.me/+InviteHash</code> <i>(private group)</i>\n\
             • <code>/gcjoin @groupusername</code> <i>(public group)</i>\n\n\
             <b>Then:</b>\n\
             1. Start a <b>Voice Chat</b> in that group.\n\
             2. Run <code>/join {target}</code> or <code>/settarget {target}</code> &amp; reply <code>/play</code>!</blockquote>",
            ctx.icon("WARN")
        );
    }
    if low.contains("no_active_vc") || low.contains("no active voice chat") {
        return format!(
            "{} <b>No Active Voice Chat</b>\n\
             <blockquote>Target: <code>{target}</code>\n\n\
             Turn ON the Voice Chat in that group first, then send your voice note or <code>/play</code> again.</blockquote>",
            ctx.icon("WARN")
        );
    }
    if low.contains("groupcall_forbidden") || low.contains("chat_write_forbidden") {
        return format!(
            "{} <b>Permission Denied in Group</b>\n\
             <blockquote>Target: <code>{target}</code>\n\n\
             Check that the assistant is allowed to join and speak in the Voice Chat (not muted/banned).</blockquote>",
            ctx.icon("LOCK")
        );
    }
    format!(
        "{} <b>Stream Failed</b>\n\
         <blockquote>Target: <code>{target}</code>\n\
         Reason: <code>{}</code>\n\n\
         <i>Check: assistant in group · VC active · <code>/settarget -100...</code></i></blockquote>",
        ctx.icon("CLOSE"),
        escape_html(raw)
    )
}

/// Returns `Some(is_video)` for voice notes, audio files, audio documents, or videos.
fn is_playable_media(raw_msg: &ferogram::update::IncomingMessage) -> Option<bool> {
    let Some(tl::enums::MessageMedia::Document(doc)) = raw_msg.media() else {
        return None;
    };
    let Some(tl::enums::Document::Document(d)) = doc.document.as_ref() else {
        return None;
    };
    if d.mime_type.starts_with("audio/")
        || d.attributes
            .iter()
            .any(|a| matches!(a, tl::enums::DocumentAttribute::Audio(_)))
    {
        return Some(false);
    }
    if d.mime_type.starts_with("video/")
        || d.attributes
            .iter()
            .any(|a| matches!(a, tl::enums::DocumentAttribute::Video(_)))
    {
        return Some(true);
    }
    None
}

fn parse_command(text: &str) -> Option<(String, &str)> {
    let trimmed = text.trim();
    let rest = trimmed.strip_prefix('/')?;
    let (head, args) = match rest.split_once(char::is_whitespace) {
        Some((h, a)) => (h, a.trim()),
        None => (rest, ""),
    };
    let cmd = head.split('@').next()?.trim().to_ascii_lowercase();
    if cmd.is_empty() {
        return None;
    }
    Some((cmd, args))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_commands_cleanly() {
        assert_eq!(
            parse_command("/emoji@MyBot auto"),
            Some(("emoji".into(), "auto"))
        );
        assert_eq!(parse_command("/connect"), Some(("connect".into(), "")));
        assert_eq!(parse_command("/cancel"), Some(("cancel".into(), "")));
        assert_eq!(parse_command("hello world"), None);
    }
}
