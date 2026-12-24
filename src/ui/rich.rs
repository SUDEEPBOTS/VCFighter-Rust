//! Rich HTML message card builders and styled Bot API 9.4+ inline keyboards
//! with adaptive Premium custom emoji support (`is_premium` -> custom emoji, normal -> Unicode).

use crate::config::{CallSettings, DspSettings, EmojiMode, StreamMode};
use crate::ui::emoji::{escape_html, pack_counts, small_caps, EmojiCtx};
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum BtnStyle {
    Primary,
    Success,
    Danger,
}

#[derive(Debug, Clone, Serialize)]
pub struct RichButton {
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub callback_data: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon_custom_emoji_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub style: Option<BtnStyle>,
}

impl RichButton {
    pub fn cb(
        ctx: EmojiCtx,
        icon_key: Option<&str>,
        label: impl Into<String>,
        data: impl Into<String>,
    ) -> Self {
        Self::cb_styled(ctx, icon_key, label, data, None)
    }

    pub fn cb_styled(
        ctx: EmojiCtx,
        icon_key: Option<&str>,
        label: impl Into<String>,
        data: impl Into<String>,
        style: Option<BtnStyle>,
    ) -> Self {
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
            style,
        }
    }

    pub fn link_styled(
        ctx: EmojiCtx,
        icon_key: Option<&str>,
        label: impl Into<String>,
        url: impl Into<String>,
        style: Option<BtnStyle>,
    ) -> Self {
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
            style,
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

#[allow(clippy::too_many_arguments)]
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
            RichButton::cb_styled(ctx, Some("SETTINGS"), "Control Panel", "panel:home", Some(BtnStyle::Primary)),
            RichButton::cb_styled(ctx, Some("SLIDERS"), "DSP Studio", "panel:dsp", Some(BtnStyle::Success)),
        ],
        vec![
            RichButton::cb(ctx, Some("INFO"), "Commands", "panel:help"),
            RichButton::cb(ctx, Some("PING"), "Stats & Ping", "panel:ping"),
        ],
        vec![
            RichButton::link_styled(ctx, Some("MEGAPHONE"), "Updates", support_url, Some(BtnStyle::Primary)),
            RichButton::link_styled(ctx, Some("BOX"), "GitHub", source_url, None),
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
         ▸ <code>/join [chat_id]</code> — Connect assistants to VC\n\
         ▸ <code>/leave [chat_id]</code> — Disconnect assistants\n\
         ▸ <code>/stop</code> — Stop active streams &amp; cleanup temp files\n\
         ▸ <code>/loop &lt;on|off&gt;</code> — Toggle continuous replay\n\
         ▸ <code>/dm</code> / <code>/auto</code> — Switch streaming mode</blockquote>\n\n\
         <blockquote expandable>{sliders} <b>{dsp}</b>\n\
         ▸ <code>/dsp</code> — Open interactive DSP Studio\n\
         ▸ <code>/preset &lt;clean|bass|max|deep|high&gt;</code> — Quick preset\n\
         ▸ <code>/vol &lt;0.1-50&gt;</code> — Set output gain\n\
         ▸ <code>/bass &lt;0-40&gt;</code> — Set low-shelf bass boost (dB)\n\
         ▸ <code>/pitch &lt;normal|demon|chipmunk&gt;</code> — Pitch profile</blockquote>\n\n\
         <blockquote expandable>{gear} <b>{ctrl}</b>\n\
         ▸ <code>/config</code> — Full interactive control panel\n\
         ▸ <code>/emoji &lt;auto|premium|standard&gt;</code> — Adaptive emoji mode\n\
         ▸ <code>/stats</code> / <code>/ping</code> — Live latency &amp; system stats\n\
         ▸ <code>/id</code> — Your ID, Chat ID &amp; Premium status\n\
         ▸ <code>/targets</code> — Saved target voice chats</blockquote>\n\n\
         <blockquote expandable>{shield} <b>{admin}</b>\n\
         ▸ <code>/userbots</code> — Connected assistant pool &amp; RTT\n\
         ▸ <code>/addub &lt;session&gt;</code> — Hot-add assistant session\n\
         ▸ <code>/delub &lt;index&gt;</code> — Disconnect &amp; remove assistant\n\
         ▸ <code>/addsudo &lt;id|reply&gt;</code> / <code>/delsudo</code> / <code>/sudolist</code></blockquote>",
        info = ctx.icon("INFO"),
        hdr = small_caps("COMMAND REFERENCE"),
        mic = ctx.icon("MIC"),
        vc = small_caps("VOICE CONTROLS"),
        sliders = ctx.icon("SLIDERS"),
        dsp = small_caps("AUDIO DSP"),
        gear = ctx.icon("SETTINGS"),
        ctrl = small_caps("PANELS & TELEMETRY"),
        shield = ctx.icon("SHIELD"),
        admin = small_caps("OWNER CONTROLS"),
    );
    let buttons = vec![vec![
        RichButton::cb_styled(ctx, Some("BACK"), "Back", "panel:home", Some(BtnStyle::Primary)),
        RichButton::cb_styled(ctx, Some("CLOSE"), "Close", "panel:close", Some(BtnStyle::Danger)),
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
         <blockquote>▸ {mic} <b>Mode:</b> <code>{mode}</code> · <b>Loop:</b> <code>{lp}</code>\n\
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
        lp = if call.loop_enabled { "ON" } else { "OFF" },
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

    let dm_style = if mode == StreamMode::Dm { Some(BtnStyle::Success) } else { None };
    let auto_style = if mode == StreamMode::Auto { Some(BtnStyle::Success) } else { None };

    let buttons = vec![
        vec![
            RichButton::cb_styled(ctx, Some("MIC"), "Mode: DM", "set:mode:dm", dm_style),
            RichButton::cb_styled(ctx, Some("LOOP"), "Mode: Auto", "set:mode:auto", auto_style),
        ],
        vec![
            RichButton::cb_styled(ctx, Some("SLIDERS"), "DSP Studio", "panel:dsp", Some(BtnStyle::Primary)),
            RichButton::cb_styled(ctx, Some("VOLUME_UP"), "Audio Engine", "panel:audio", Some(BtnStyle::Primary)),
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
            RichButton::cb_styled(ctx, Some("CLOSE"), "Close", "panel:close", Some(BtnStyle::Danger)),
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
         <i>Active Profile:</i> <b>{prof}</b>",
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
            RichButton::cb_styled(ctx, Some("SPARKLES"), "Clean", "dsp:preset:clean", None),
            RichButton::cb_styled(ctx, Some("FIRE"), "Bass Boost", "dsp:preset:bass", Some(BtnStyle::Primary)),
            RichButton::cb_styled(ctx, Some("BOLT"), "Studio Max", "dsp:preset:max", Some(BtnStyle::Danger)),
        ],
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
            RichButton::cb_styled(
                ctx,
                None,
                format!("Comp: {}", on(dsp.compressor)),
                "dsp:toggle:comp",
                if dsp.compressor { Some(BtnStyle::Success) } else { None },
            ),
            RichButton::cb_styled(
                ctx,
                None,
                format!("Lim: {}", on(dsp.limiter)),
                "dsp:toggle:lim",
                if dsp.limiter { Some(BtnStyle::Success) } else { None },
            ),
            RichButton::cb_styled(
                ctx,
                None,
                format!("Echo: {}", on(dsp.echo)),
                "dsp:toggle:echo",
                if dsp.echo { Some(BtnStyle::Success) } else { None },
            ),
        ],
        vec![
            RichButton::cb(ctx, Some("MIC"), format!("Pitch: {}", dsp.pitch.as_str()), "dsp:pitch:cycle"),
            RichButton::cb(ctx, Some("REFRESH"), "Reset", "dsp:reset"),
        ],
        vec![
            RichButton::cb_styled(ctx, Some("BACK"), "Back", "panel:home", Some(BtnStyle::Primary)),
            RichButton::cb_styled(ctx, Some("CLOSE"), "Close", "panel:close", Some(BtnStyle::Danger)),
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
    let lp = if call.loop_enabled { "ON" } else { "OFF" };
    let html = format!(
        "{vol} <b>{hdr}</b>\n\n\
         <blockquote>▸ <b>Stream Type:</b> <code>{st}</code>\n\
         ▸ <b>Quality Tier:</b> <code>{q}</code>\n\
         ▸ <b>Noise Suppression:</b> <code>{ns}</code>\n\
         ▸ <b>Auto Loop:</b> <code>{lp}</code></blockquote>",
        vol = ctx.icon("VOLUME_UP"),
        hdr = small_caps("AUDIO ENGINE SETTINGS"),
        st = escape_html(&call.stream_type.to_ascii_uppercase()),
        q = escape_html(&call.quality.to_ascii_uppercase()),
    );
    let buttons = vec![
        vec![
            RichButton::cb_styled(
                ctx,
                Some("MUSIC"),
                "Audio",
                "audio:type:audio",
                if call.stream_type == "audio" { Some(BtnStyle::Success) } else { None },
            ),
            RichButton::cb_styled(
                ctx,
                Some("VIDEO"),
                "Video",
                "audio:type:video",
                if call.stream_type == "video" { Some(BtnStyle::Success) } else { None },
            ),
        ],
        vec![
            RichButton::cb_styled(
                ctx,
                None,
                "Low",
                "audio:qual:low",
                if call.quality == "low" { Some(BtnStyle::Primary) } else { None },
            ),
            RichButton::cb_styled(
                ctx,
                None,
                "Medium",
                "audio:qual:medium",
                if call.quality == "medium" { Some(BtnStyle::Primary) } else { None },
            ),
            RichButton::cb_styled(
                ctx,
                None,
                "High",
                "audio:qual:high",
                if call.quality == "high" { Some(BtnStyle::Primary) } else { None },
            ),
        ],
        vec![
            RichButton::cb_styled(
                ctx,
                Some("SHIELD"),
                format!("NS: {ns}"),
                "audio:ns:toggle",
                if call.noise_suppression { Some(BtnStyle::Success) } else { None },
            ),
            RichButton::cb_styled(
                ctx,
                Some("LOOP"),
                format!("Loop: {lp}"),
                "audio:loop:toggle",
                if call.loop_enabled { Some(BtnStyle::Success) } else { None },
            ),
        ],
        vec![RichButton::cb_styled(ctx, Some("BACK"), "Back", "panel:home", Some(BtnStyle::Primary))],
    ];
    RichCard {
        html,
        buttons,
        premium_used: ctx.premium,
    }
}

#[allow(clippy::too_many_arguments)]
pub fn build_ping_card(
    ctx: EmojiCtx,
    bot_rtt_ms: u128,
    db_rtt_ms: u128,
    uptime_sec: u64,
    assistants_online: usize,
    active_calls: usize,
    targets_count: usize,
    sudo_count: usize,
    mem_used_mb: u64,
) -> RichCard {
    let hrs = uptime_sec / 3600;
    let mins = (uptime_sec % 3600) / 60;
    let secs = uptime_sec % 60;
    let (m_cnt, s_cnt, h_cnt) = pack_counts();
    let html = format!(
        "{ping} <b>{hdr}</b>\n\n\
         <blockquote>▸ {bolt} <b>Bot MTProto RTT:</b> <code>{bot_rtt_ms} ms</code>\n\
         ▸ {db} <b>MongoDB Ping:</b> <code>{db_rtt_ms} ms</code>\n\
         ▸ {users} <b>Assistants Online:</b> <code>{assistants_online}</code>\n\
         ▸ {mic} <b>Active Streams:</b> <code>{active_calls}</code> · <b>Targets:</b> <code>{targets_count}</code>\n\
         ▸ {crown} <b>Sudo Users:</b> <code>{sudo_count}</code>\n\
         ▸ {cpu} <b>RAM Usage:</b> <code>{mem_used_mb} MB</code>\n\
         ▸ {timer} <b>Uptime:</b> <code>{hrs}h {mins}m {secs}s</code>\n\
         ▸ {sparkles} <b>Emoji Registry:</b> <code>{}</code> ({m_cnt}M/{s_cnt}S/{h_cnt}H)</blockquote>",
        m_cnt + s_cnt + h_cnt,
        ping = ctx.icon("PING"),
        hdr = small_caps("LIVE TELEMETRY"),
        bolt = ctx.icon("BOLT"),
        db = ctx.icon("DB"),
        users = ctx.icon("USERS"),
        mic = ctx.icon("MIC"),
        crown = ctx.icon("CROWN"),
        cpu = ctx.icon("CPU"),
        timer = ctx.icon("TIMER"),
        sparkles = ctx.icon("SPARKLES"),
    );
    let buttons = vec![vec![
        RichButton::cb_styled(ctx, Some("REFRESH"), "Refresh", "panel:ping", Some(BtnStyle::Success)),
        RichButton::cb_styled(ctx, Some("BACK"), "Back", "panel:home", Some(BtnStyle::Primary)),
    ]];
    RichCard {
        html,
        buttons,
        premium_used: ctx.premium,
    }
}

pub fn build_userbots_card(ctx: EmojiCtx, lines: &[String]) -> RichCard {
    let body = if lines.is_empty() {
        "<i>No assistant sessions connected yet. Use <code>/addub &lt;session&gt;</code>.</i>".to_string()
    } else {
        lines.join("\n")
    };
    let html = format!(
        "{users} <b>{hdr}</b>\n\n<blockquote>{body}</blockquote>",
        users = ctx.icon("USERS"),
        hdr = small_caps("ASSISTANT POOL"),
    );
    let buttons = vec![vec![
        RichButton::cb_styled(ctx, Some("REFRESH"), "Refresh", "panel:userbots", Some(BtnStyle::Success)),
        RichButton::cb_styled(ctx, Some("BACK"), "Back", "panel:home", Some(BtnStyle::Primary)),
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

    #[test]
    fn premium_start_card_includes_styles_and_custom_emoji_ids() {
        let card = build_start_card(
            EmojiCtx::new(true),
            "VCFighter",
            "0.1.0",
            "VIP",
            StreamMode::Dm,
            EmojiMode::Auto,
            2,
            "https://t.me/heartstealer_x",
            "https://github.com/SUDEEPBOTS/VCFighter-Rust",
        );
        assert_eq!(card.buttons[0][0].style, Some(BtnStyle::Primary));
        assert!(card.buttons[0][0].icon_custom_emoji_id.is_some());
    }
}
