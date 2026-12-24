//! Command router, inline panel callback controller, and adaptive Premium emoji resolver.

use crate::bot_api::BotApi;
use crate::config::{EmojiMode, StreamMode};
use crate::state::AppState;
use crate::ui::emoji::{escape_html, EmojiCtx};
use crate::ui::rich::{
    build_audio_card, build_config_card, build_dsp_card, build_help_card, build_ping_card,
    build_start_card, build_userbots_card,
};
use dashmap::DashMap;
use ferogram_tl_types as tl;
use once_cell::sync::Lazy;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use sysinfo::{Pid, System};
use tracing::{info, warn};

/// Cached `(is_premium, display_name)` keyed by Telegram `user_id`.
static USER_CACHE: Lazy<DashMap<i64, (bool, String)>> = Lazy::new(DashMap::new);

pub fn peer_to_bot_api_id(peer: &tl::enums::Peer) -> i64 {
    match peer {
        tl::enums::Peer::Channel(c) => -1_000_000_000_000 - c.channel_id,
        tl::enums::Peer::Chat(c) => -c.chat_id,
        tl::enums::Peer::User(u) => u.user_id,
    }
}

/// Resolve `(is_premium, first_name)` via MTProto and cache in RAM.
pub async fn resolve_user_meta(client: &ferogram::Client, user_id: i64) -> (bool, String) {
    if let Some(cached) = USER_CACHE.get(&user_id) {
        return cached.value().clone();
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
                    USER_CACHE.insert(user_id, meta.clone());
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

    // Seed live InputGroupCall when a voice chat starts.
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

    // Handle commands
    if let Some(text) = raw_msg.text() {
        if let Some((cmd, args)) = parse_command(text) {
            dispatch_command(
                &bot_client,
                &bot_api,
                &state,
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

    // Handle DM voice/audio streaming when in DM mode
    if is_private && state.is_authorized(sender_id).await {
        let settings = state.db.settings().await;
        if settings.mode == StreamMode::Dm && is_audio_media(&raw_msg) {
            let target = match state.db.primary_target().await.ok().flatten() {
                Some(t) => t,
                None => {
                    bot_api
                        .send_text(
                            chat_id,
                            Some(msg_id),
                            &format!(
                                "{} No active target chat set. Use <code>/join &lt;chat_id&gt;</code> first.",
                                ctx.icon("WARN")
                            ),
                            ctx,
                        )
                        .await;
                    return;
                }
            };
            let Some(media) = raw_msg.media() else {
                return;
            };
            let dest = PathBuf::from(&state.cfg.recordings_dir)
                .join(format!("dm_{sender_id}_{msg_id}.ogg"));
            if let Some(parent) = dest.parent() {
                let _ = tokio::fs::create_dir_all(parent).await;
            }
            if let Err(e) = bot_client
                .download_media(media, ferogram::media::MediaQuality::Highest, &dest, None)
                .await
            {
                bot_api
                    .send_text(
                        chat_id,
                        Some(msg_id),
                        &format!("{} Download failed: <code>{}</code>", ctx.icon("CLOSE"), escape_html(&e.to_string())),
                        ctx,
                    )
                    .await;
                return;
            }
            let dsp = state.db.dsp().await;
            match state.voice.play_file(target, &dest, &dsp, false, false).await {
                Ok(n) => {
                    bot_api
                        .send_text(
                            chat_id,
                            Some(msg_id),
                            &format!(
                                "{} Streaming audio in <code>{target}</code> via <b>{n}</b> assistant(s) (DSP: <code>{}</code>)",
                                ctx.icon("CHECK"),
                                dsp.profile_name()
                            ),
                            ctx,
                        )
                        .await;
                }
                Err(e) => {
                    bot_api
                        .send_text(
                            chat_id,
                            Some(msg_id),
                            &format!("{} Stream failed: <code>{}</code>", ctx.icon("CLOSE"), escape_html(&e.to_string())),
                            ctx,
                        )
                        .await;
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn dispatch_command(
    bot_client: &ferogram::Client,
    bot_api: &BotApi,
    state: &AppState,
    chat_id: i64,
    sender_id: i64,
    msg_id: i32,
    _is_private: bool,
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
            let card = build_help_card(ctx);
            let _ = bot_api.send_card(chat_id, Some(msg_id), &card).await;
        }
        "ping" => {
            let card = build_live_ping(bot_client, state, ctx).await;
            let _ = bot_api.send_card(chat_id, Some(msg_id), &card).await;
        }
        "config" | "settings" => {
            if !require_auth(bot_api, state, chat_id, sender_id, msg_id, ctx).await {
                return;
            }
            let card = build_live_config(state, ctx).await;
            let _ = bot_api.send_card(chat_id, Some(msg_id), &card).await;
        }
        "emoji" => {
            if !require_auth(bot_api, state, chat_id, sender_id, msg_id, ctx).await {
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
                            "{} <b>Emoji Mode:</b> <code>{}</code>\nYour account Premium: <code>{}</code>\n\nUsage: <code>/emoji auto|premium|standard</code>",
                            ctx.icon("DIAMOND"),
                            s.emoji_mode.label(),
                            user_premium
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
                    &format!(
                        "{} Emoji mode set to <b>{}</b> (showing <b>{}</b> for you)",
                        new_ctx.icon("CHECK"),
                        new_mode.label(),
                        if new_ctx.premium { "Premium" } else { "Standard" }
                    ),
                    new_ctx,
                )
                .await;
        }
        "dm" => {
            if !require_auth(bot_api, state, chat_id, sender_id, msg_id, ctx).await {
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
            if !require_auth(bot_api, state, chat_id, sender_id, msg_id, ctx).await {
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
        "join" => {
            if !require_auth(bot_api, state, chat_id, sender_id, msg_id, ctx).await {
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
                    bot_api
                        .send_text(
                            chat_id,
                            Some(msg_id),
                            &format!("{} Join failed: <code>{}</code>", ctx.icon("CLOSE"), escape_html(&e.to_string())),
                            ctx,
                        )
                        .await;
                }
            }
        }
        "leave" => {
            if !require_auth(bot_api, state, chat_id, sender_id, msg_id, ctx).await {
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
            if !require_auth(bot_api, state, chat_id, sender_id, msg_id, ctx).await {
                return;
            }
            let n = state.voice.stop_all(None).await;
            bot_api
                .send_text(
                    chat_id,
                    Some(msg_id),
                    &format!("{} Stopped <b>{n}</b> active stream(s).", ctx.icon("STOP")),
                    ctx,
                )
                .await;
        }
        "userbots" => {
            if !state.is_owner(sender_id).await {
                bot_api
                    .send_text(chat_id, Some(msg_id), &format!("{} Owner only.", ctx.icon("LOCK")), ctx)
                    .await;
                return;
            }
            let lines = state.pool.status_lines().await;
            let card = build_userbots_card(ctx, &lines);
            let _ = bot_api.send_card(chat_id, Some(msg_id), &card).await;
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
        _ => {}
    }
}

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

    // Mutating panels require authorization.
    if !state.is_authorized(user_id).await {
        bot_api
            .answer_callback(query_id, Some("Authorized users only."), true)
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
            let lines = state.pool.status_lines().await;
            bot_api.answer_callback(query_id, None, false).await;
            let _ = bot_api.edit_card(chat_id, message_id, &build_userbots_card(ctx, &lines)).await;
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
                .answer_callback(query_id, Some(&format!("Emoji: {}", next.label())), false)
                .await;
            let card = build_live_config(&state, updated_ctx).await;
            let _ = bot_api.edit_card(chat_id, message_id, &card).await;
        }
        "dsp:vol:1" | "dsp:vol:3" | "dsp:vol:10" => {
            let v: f32 = data.rsplit(':').next().and_then(|s| s.parse().ok()).unwrap_or(1.0);
            let dsp = state.db.update_dsp(|d| d.volume = v).await.unwrap_or_default();
            bot_api.answer_callback(query_id, Some(&format!("Volume: {v:.1}x")), false).await;
            let _ = bot_api.edit_card(chat_id, message_id, &build_dsp_card(ctx, &dsp)).await;
        }
        "dsp:bass:0" | "dsp:bass:15" | "dsp:bass:30" => {
            let b: i32 = data.rsplit(':').next().and_then(|s| s.parse().ok()).unwrap_or(0);
            let dsp = state.db.update_dsp(|d| d.bass = b).await.unwrap_or_default();
            bot_api.answer_callback(query_id, Some(&format!("Bass: +{b} dB")), false).await;
            let _ = bot_api.edit_card(chat_id, message_id, &build_dsp_card(ctx, &dsp)).await;
        }
        "dsp:toggle:comp" => {
            let dsp = state.db.update_dsp(|d| d.compressor = !d.compressor).await.unwrap_or_default();
            bot_api.answer_callback(query_id, Some("Compressor toggled"), false).await;
            let _ = bot_api.edit_card(chat_id, message_id, &build_dsp_card(ctx, &dsp)).await;
        }
        "dsp:toggle:lim" => {
            let dsp = state.db.update_dsp(|d| d.limiter = !d.limiter).await.unwrap_or_default();
            bot_api.answer_callback(query_id, Some("Limiter toggled"), false).await;
            let _ = bot_api.edit_card(chat_id, message_id, &build_dsp_card(ctx, &dsp)).await;
        }
        "dsp:toggle:echo" => {
            let dsp = state.db.update_dsp(|d| d.echo = !d.echo).await.unwrap_or_default();
            bot_api.answer_callback(query_id, Some("Echo toggled"), false).await;
            let _ = bot_api.edit_card(chat_id, message_id, &build_dsp_card(ctx, &dsp)).await;
        }
        "dsp:pitch:cycle" => {
            let dsp = state.db.update_dsp(|d| d.pitch = d.pitch.next()).await.unwrap_or_default();
            bot_api.answer_callback(query_id, Some(dsp.pitch.label()), false).await;
            let _ = bot_api.edit_card(chat_id, message_id, &build_dsp_card(ctx, &dsp)).await;
        }
        "dsp:reset" => {
            let dsp = state.db.reset_dsp().await.unwrap_or_default();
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
        _ => {
            bot_api.answer_callback(query_id, None, false).await;
        }
    }
}

async fn require_auth(
    bot_api: &BotApi,
    state: &AppState,
    chat_id: i64,
    sender_id: i64,
    msg_id: i32,
    ctx: EmojiCtx,
) -> bool {
    if state.is_authorized(sender_id).await {
        return true;
    }
    bot_api
        .send_text(
            chat_id,
            Some(msg_id),
            &format!("{} Authorized users only.", ctx.icon("LOCK")),
            ctx,
        )
        .await;
    false
}

async fn build_live_config(state: &AppState, ctx: EmojiCtx) -> crate::ui::rich::RichCard {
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
) -> crate::ui::rich::RichCard {
    let t0 = Instant::now();
    let _ = tokio::time::timeout(
        Duration::from_secs(2),
        bot_client.invoke(&tl::functions::Ping { ping_id: 42 }),
    )
    .await;
    let bot_rtt = t0.elapsed().as_millis();
    let db_rtt = state.db.ping_ms().await;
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
        mem_mb,
    )
}

fn is_audio_media(raw_msg: &ferogram::update::IncomingMessage) -> bool {
    let Some(tl::enums::MessageMedia::Document(doc)) = raw_msg.media() else {
        return false;
    };
    let Some(tl::enums::Document::Document(d)) = doc.document.as_ref() else {
        return false;
    };
    d.mime_type.starts_with("audio/")
        || d.attributes
            .iter()
            .any(|a| matches!(a, tl::enums::DocumentAttribute::Audio(_)))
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
        assert_eq!(parse_command("/config"), Some(("config".into(), "")));
        assert_eq!(parse_command("hello world"), None);
    }
}
