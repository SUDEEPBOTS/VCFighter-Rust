//! Rich HTML message card builders and inline keyboard models with adaptive
//! Premium custom emoji support (`is_premium` -> custom emoji, normal -> Unicode).

use crate::config::{CallSettings, DspSettings, EmojiMode, StreamMode};
use crate::ui::emoji::{escape_html, pack_counts, small_caps, EmojiCtx};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct RichButton {
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub callback_data: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon_custom_emoji_id: Option<String>,
}

impl RichButton {
    pub fn cb(ctx: EmojiCtx, icon_key: Option<&str>, label: impl Into<String>, data: impl Into<String>) -> Self {
        let label = label.into();
        let (text, icon_custom_emoji_id) = match icon_key {
            Some(k) if ctx.premium => (label, ctx.button_id(k).map(str::to_string)),
            Some(k) => (format!("{} {label}", EmojiCtx::fallback(k)), None),
            None => (label, None),
        };
        Self {
            text,
            callback_data: Some(data.into()),
            url: None,
            icon_custom_emoji_id,
        }
    }

    pub fn link(ctx: EmojiCtx, icon_key: Option<&str>, label: impl Into<String>, url: impl Into<String>) -> Self {
        let label = label.into();
        let (text, icon_custom_emoji_id) = match icon_key {
            Some(k) if ctx.premium => (label, ctx.button_id(k).map(str::to_string)),
            Some(k) => (format!("{} {label}", EmojiCtx::fallback(k)), None),
            None => (label, None),
        };
        Self {
            text,
            callback_data: None,
            url: Some(url.into()),
            icon_custom_emoji_id,
        }
    }
}

pub type Keyboard = Vec<Vec<RichButton>>;

#[derive(Debug, Clone)]
pub struct RichCard {
    pub html: String,
    pub buttons: Keyboard,
    pub premium_used: bool,
}

impl RichCard {
    /// Produce a safe plain-Unicode fallback copy if Telegram rejects custom emoji entities.
    pub fn stripped_fallback(&self) -> String {
        let mut out = String::with_capacity(self.html.len());
        let mut rest = self.html.as_str();
        while let Some(start) = rest.find("<tg-emoji ") {
            out.push_str(&rest[..start]);
            let after = &rest[start..];
            if let Some(gt) = after.find('>') {
                let inner = &after[gt + 1..];
                if let Some(end) = inner.find("</tg-emoji>") {
                    out.push_str(&inner[..end]);
                    rest = &inner[end + "</tg-emoji>".len()..];
                    continue;
                }
            }
            out.push_str(after);
            rest = "";
        }
        out.push_str(rest);
        out
    }
}

pub fn build_start_card(
    ctx: EmojiCtx,
    bot_name: &str,
    version: &str,
    user_name: &str,
    mode: StreamMode,
    emoji_mode: EmojiMode,
    assistants: usize,
    support_url: &str,
    source_url: &str,
) -> RichCard {
    let badge = if ctx.premium {
        format!("{} <b>Premium UI Active</b>", ctx.icon("DIAMOND"))
    } else {
        format!("{} <b>Standard UI</b>", ctx.icon("SPARKLES"))
    };
    let html = format!(
        "{bolt} <b>{title}</b> <code>v{ver}</code>\n\
         <blockquote>{hi} <b>{user}</b> — native Rust Telegram Voice Chat &amp; real-time Audio DSP engine.\n\
         {badge}</blockquote>\n\n\
         <blockquote expandable>{cpu} <b>{sys_hdr}</b>\n\
         ▸ {mic} <b>Mode:</b> <code>{mode}</code>\n\
         ▸ {users} <b>Assistants Online:</b> <code>{assistants}</code>\n\
         ▸ {sparkles} <b>Emoji Mode:</b> <code>{emode}</code>\n\
         ▸ {sliders} <b>DSP Engine:</b> <code>In-Memory PCM + FFmpeg</code></blockquote>",
        bolt = ctx.icon("BOLT"),
        title = escape_html(&small_caps(&format!("{bot_name} Rust"))),
        ver = escape_html(version),
        hi = ctx.icon("SPARKLES"),
        user = escape_html(user_name),
        badge = badge,
        cpu = ctx.icon("CPU"),
        sys_hdr = small_caps("LIVE STATUS"),
        mic = ctx.icon("MIC"),
        mode = mode.as_str().to_ascii_uppercase(),
        users = ctx.icon("USERS"),
        sparkles = ctx.icon("SPARKLES"),
        emode = emoji_mode.label(),
        sliders = ctx.icon("SLIDERS"),
    );

    let buttons = vec![
        vec![
            RichButton::cb(ctx, Some("SETTINGS"), "Control Panel", "panel:home"),
            RichButton::cb(ctx, Some("SLIDERS"), "DSP Studio", "panel:dsp"),
        ],
        vec![
            RichButton::cb(ctx, Some("INFO"), "Commands", "panel:help"),
            RichButton::cb(ctx, Some("PING"), "Ping & Stats", "panel:ping"),
        ],
        vec![
            RichButton::link(ctx, Some("MEGAPHONE"), "Updates", support_url),
            RichButton::link(ctx, Some("BOX"), "Source", source_url),
        ],
    ];
    RichCard {
        html,
        buttons,
        premium_used: ctx.premium,
    }
}

pub fn build_help_card(ctx: EmojiCtx) -> RichCard {
    let html = format!(
        "{info} <b>{hdr}</b>\n\n\
         <blockquote expandable>{mic} <b>{vc}</b>\n\
         ▸ <code>/join &lt;chat_id&gt;</code> — Connect assistants to VC\n\
         ▸ <code>/leave &lt;chat_id&gt;</code> — Disconnect assistants\n\
         ▸ <code>/stop</code> — Stop stream &amp; clear loop\n\
         ▸ <code>/dm</code> — DM voice-note streaming mode\n\
         ▸ <code>/auto</code> — Live voice capture mode</blockquote>\n\n\
         <blockquote expandable>{sliders} <b>{ctrl}</b>\n\
         ▸ <code>/config</code> — Interactive inline control panel\n\
         ▸ <code>/emoji &lt;auto|premium|standard&gt;</code> — Adaptive emoji mode\n\
         ▸ <code>/ping</code> — Bot, DB &amp; assistant latency\n\
         ▸ <code>/userbots</code> — Connected assistant pool status</blockquote>\n\n\
         <blockquote expandable>{shield} <b>{admin}</b>\n\
         ▸ <code>/addsudo &lt;id|reply&gt;</code> — Grant sudo access\n\
         ▸ <code>/delsudo &lt;id|reply&gt;</code> — Revoke sudo access\n\
         ▸ <code>/sudolist</code> — View authorized users</blockquote>",
        info = ctx.icon("INFO"),
        hdr = small_caps("COMMAND REFERENCE"),
        mic = ctx.icon("MIC"),
        vc = small_caps("VOICE CONTROLS"),
        sliders = ctx.icon("SLIDERS"),
        ctrl = small_caps("DSP & UI PANELS"),
        shield = ctx.icon("SHIELD"),
        admin = small_caps("OWNER CONTROLS"),
    );
    let buttons = vec![vec![
        RichButton::cb(ctx, Some("BACK"), "Back", "panel:home"),
        RichButton::cb(ctx, Some("CLOSE"), "Close", "panel:close"),
    ]];
    RichCard {
        html,
        buttons,
        premium_used: ctx.premium,
    }
}

pub fn build_config_card(
    ctx: EmojiCtx,
    mode: StreamMode,
    emoji_mode: EmojiMode,
    dsp: &DspSettings,
    call: &CallSettings,
    assistants_online: usize,
    targets_count: usize,
) -> RichCard {
    let (m_cnt, s_cnt, h_cnt) = pack_counts();
    let html = format!(
        "{gear} <b>{hdr}</b>\n\n\
         <blockquote>▸ {mic} <b>Mode:</b> <code>{mode}</code>\n\
         ▸ {sliders} <b>DSP Profile:</b> <code>{profile}</code>\n\
         ▸ {vol} <b>Stream:</b> <code>{stype}</code> / <code>{qual}</code>\n\
         ▸ {sparkles} <b>Emoji Mode:</b> <code>{emode}</code> ({active_ui})\n\
         ▸ {users} <b>Assistants:</b> <code>{assistants_online}</code> online · <code>{targets_count}</code> targets</blockquote>\n\
         <blockquote expandable>{star} <b>Emoji Packs Loaded:</b>\n\
         Musiciconis: <code>{m_cnt}</code> · StatusPackNew: <code>{s_cnt}</code> · SoLo_HaMiD: <code>{h_cnt}</code>\n\
         Premium users automatically see custom emojis; normal users see clean Unicode.</blockquote>",
        gear = ctx.icon("SETTINGS"),
        hdr = small_caps("CONTROL CENTER"),
        mic = ctx.icon("MIC"),
        mode = mode.as_str().to_ascii_uppercase(),
        sliders = ctx.icon("SLIDERS"),
        profile = dsp.profile_name(),
        vol = ctx.icon("VOLUME_UP"),
        stype = escape_html(&call.stream_type),
        qual = escape_html(&call.quality),
        sparkles = ctx.icon("SPARKLES"),
        emode = emoji_mode.label(),
        active_ui = if ctx.premium { "Premium" } else { "Standard" },
        users = ctx.icon("USERS"),
        star = ctx.icon("STAR"),
    );

    let buttons = vec![
        vec![
            RichButton::cb(ctx, Some("MIC"), "Mode: DM", "set:mode:dm"),
            RichButton::cb(ctx, Some("LOOP"), "Mode: Auto", "set:mode:auto"),
        ],
        vec![
            RichButton::cb(ctx, Some("SLIDERS"), "DSP Studio", "panel:dsp"),
            RichButton::cb(ctx, Some("VOLUME_UP"), "Audio Engine", "panel:audio"),
        ],
        vec![
            RichButton::cb(
                ctx,
                Some("DIAMOND"),
                format!("Emoji: {}", emoji_mode.label()),
                "set:emoji:cycle",
            ),
            RichButton::cb(ctx, Some("PING"), "Telemetry", "panel:ping"),
        ],
        vec![
            RichButton::cb(ctx, Some("USERS"), "Userbots", "panel:userbots"),
            RichButton::cb(ctx, Some("CLOSE"), "Close", "panel:close"),
        ],
    ];
    RichCard {
        html,
        buttons,
        premium_used: ctx.premium,
    }
}

pub fn build_dsp_card(ctx: EmojiCtx, dsp: &DspSettings) -> RichCard {
    let on = |b: bool| if b { "ON" } else { "OFF" };
    let html = format!(
        "{sl} <b>{hdr}</b>\n\n\
         <blockquote>▸ {vol} <b>Volume:</b> <code>{v:.1}x</code>\n\
         ▸ {fire} <b>Bass EQ:</b> <code>+{bass} dB</code>\n\
         ▸ {mic} <b>Pitch:</b> <code>{pitch}</code>\n\
         ▸ {check} <b>Compressor:</b> <code>{comp}</code>\n\
         ▸ {shield} <b>Limiter (-0.5dB):</b> <code>{lim}</code>\n\
         ▸ {loop_} <b>Echo:</b> <code>{echo}</code></blockquote>\n\
         <i>Profile:</i> <b>{prof}</b>",
        sl = ctx.icon("SLIDERS"),
        hdr = small_caps("REAL-TIME DSP STUDIO"),
        vol = ctx.icon("VOLUME_UP"),
        v = dsp.volume,
        fire = ctx.icon("FIRE"),
        bass = dsp.bass,
        mic = ctx.icon("MIC"),
        pitch = dsp.pitch.label(),
        check = ctx.icon("CHECK"),
        comp = on(dsp.compressor),
        shield = ctx.icon("SHIELD"),
        lim = on(dsp.limiter),
        loop_ = ctx.icon("LOOP"),
        echo = on(dsp.echo),
        prof = dsp.profile_name(),
    );

    let buttons = vec![
        vec![
            RichButton::cb(ctx, Some("VOLUME_DOWN"), "Vol 1x", "dsp:vol:1"),
            RichButton::cb(ctx, Some("VOLUME_UP"), "Vol 3x", "dsp:vol:3"),
            RichButton::cb(ctx, Some("FIRE"), "Vol 10x", "dsp:vol:10"),
        ],
        vec![
            RichButton::cb(ctx, Some("MUSIC"), "Bass 0", "dsp:bass:0"),
            RichButton::cb(ctx, Some("FIRE"), "Bass 15", "dsp:bass:15"),
            RichButton::cb(ctx, Some("BOLT"), "Bass 30", "dsp:bass:30"),
        ],
        vec![
            RichButton::cb(ctx, None, format!("Comp: {}", on(dsp.compressor)), "dsp:toggle:comp"),
            RichButton::cb(ctx, None, format!("Lim: {}", on(dsp.limiter)), "dsp:toggle:lim"),
            RichButton::cb(ctx, None, format!("Echo: {}", on(dsp.echo)), "dsp:toggle:echo"),
        ],
        vec![
            RichButton::cb(ctx, Some("MIC"), format!("Pitch: {}", dsp.pitch.as_str()), "dsp:pitch:cycle"),
            RichButton::cb(ctx, Some("REFRESH"), "Reset", "dsp:reset"),
        ],
        vec![
            RichButton::cb(ctx, Some("BACK"), "Back", "panel:home"),
            RichButton::cb(ctx, Some("CLOSE"), "Close", "panel:close"),
        ],
    ];
    RichCard {
        html,
        buttons,
        premium_used: ctx.premium,
    }
}

pub fn build_audio_card(ctx: EmojiCtx, call: &CallSettings) -> RichCard {
    let ns = if call.noise_suppression { "ON" } else { "OFF" };
    let html = format!(
        "{vol} <b>{hdr}</b>\n\n\
         <blockquote>▸ <b>Stream Type:</b> <code>{st}</code>\n\
         ▸ <b>Quality Tier:</b> <code>{q}</code>\n\
         ▸ <b>Noise Suppression:</b> <code>{ns}</code></blockquote>",
        vol = ctx.icon("VOLUME_UP"),
        hdr = small_caps("AUDIO ENGINE SETTINGS"),
        st = escape_html(&call.stream_type.to_ascii_uppercase()),
        q = escape_html(&call.quality.to_ascii_uppercase()),
    );
    let buttons = vec![
        vec![
            RichButton::cb(ctx, Some("MUSIC"), "Audio", "audio:type:audio"),
            RichButton::cb(ctx, Some("VIDEO"), "Video", "audio:type:video"),
        ],
        vec![
            RichButton::cb(ctx, None, "Low", "audio:qual:low"),
            RichButton::cb(ctx, None, "Medium", "audio:qual:medium"),
            RichButton::cb(ctx, None, "High", "audio:qual:high"),
        ],
        vec![RichButton::cb(
            ctx,
            Some("SHIELD"),
            format!("Noise Suppression: {ns}"),
            "audio:ns:toggle",
        )],
        vec![RichButton::cb(ctx, Some("BACK"), "Back", "panel:home")],
    ];
    RichCard {
        html,
        buttons,
        premium_used: ctx.premium,
    }
}

pub fn build_ping_card(
    ctx: EmojiCtx,
    bot_rtt_ms: u128,
    db_rtt_ms: u128,
    uptime_sec: u64,
    assistants_online: usize,
    active_calls: usize,
    mem_used_mb: u64,
) -> RichCard {
    let hrs = uptime_sec / 3600;
    let mins = (uptime_sec % 3600) / 60;
    let secs = uptime_sec % 60;
    let html = format!(
        "{ping} <b>{hdr}</b>\n\n\
         <blockquote>▸ {bolt} <b>Bot MTProto RTT:</b> <code>{bot_rtt_ms} ms</code>\n\
         ▸ {db} <b>MongoDB Ping:</b> <code>{db_rtt_ms} ms</code>\n\
         ▸ {users} <b>Assistants Online:</b> <code>{assistants_online}</code>\n\
         ▸ {mic} <b>Active Voice Calls:</b> <code>{active_calls}</code>\n\
         ▸ {cpu} <b>RAM Usage:</b> <code>{mem_used_mb} MB</code>\n\
         ▸ {timer} <b>Uptime:</b> <code>{hrs}h {mins}m {secs}s</code></blockquote>",
        ping = ctx.icon("PING"),
        hdr = small_caps("LIVE TELEMETRY"),
        bolt = ctx.icon("BOLT"),
        db = ctx.icon("DB"),
        users = ctx.icon("USERS"),
        mic = ctx.icon("MIC"),
        cpu = ctx.icon("CPU"),
        timer = ctx.icon("TIMER"),
    );
    let buttons = vec![vec![
        RichButton::cb(ctx, Some("REFRESH"), "Refresh", "panel:ping"),
        RichButton::cb(ctx, Some("BACK"), "Back", "panel:home"),
    ]];
    RichCard {
        html,
        buttons,
        premium_used: ctx.premium,
    }
}

pub fn build_userbots_card(ctx: EmojiCtx, lines: &[String]) -> RichCard {
    let body = if lines.is_empty() {
        "<i>No assistant sessions connected yet.</i>".to_string()
    } else {
        lines.join("\n")
    };
    let html = format!(
        "{users} <b>{hdr}</b>\n\n<blockquote>{body}</blockquote>",
        users = ctx.icon("USERS"),
        hdr = small_caps("ASSISTANT POOL"),
    );
    let buttons = vec![vec![
        RichButton::cb(ctx, Some("REFRESH"), "Refresh", "panel:userbots"),
        RichButton::cb(ctx, Some("BACK"), "Back", "panel:home"),
    ]];
    RichCard {
        html,
        buttons,
        premium_used: ctx.premium,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stripped_fallback_removes_tg_emoji_tags() {
        let card = build_dsp_card(EmojiCtx::new(true), &DspSettings::default());
        assert!(card.html.contains("<tg-emoji "));
        let plain = card.stripped_fallback();
        assert!(!plain.contains("<tg-emoji "));
        assert!(!plain.contains("</tg-emoji>"));
    }

    #[test]
    fn normal_user_card_has_zero_custom_emoji_ids() {
        let card = build_start_card(
            EmojiCtx::new(false),
            "VCFighter",
            "0.1.0",
            "User",
            StreamMode::Dm,
            EmojiMode::Auto,
            1,
            "https://t.me/heartstealer_x",
            "https://github.com/SUDEEPBOTS/VCFighter-Rust",
        );
        assert!(!card.html.contains("<tg-emoji "));
        for row in &card.buttons {
            for b in row {
                assert!(b.icon_custom_emoji_id.is_none());
            }
        }
    }
}
