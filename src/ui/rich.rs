//! Rich HTML message card builders and styled Bot API 9.4+ inline keyboards
//! with adaptive Premium custom emoji support (`is_premium` -> custom emoji, normal -> Unicode).

use crate::config::{CallSettings, DspSettings, EmojiMode, StreamMode, SudoPerms};
use crate::ui::emoji::{escape_html, small_caps, EmojiCtx};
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
    let html = format!(
        "{bolt} <b>{title}</b> <code>v{ver}</code>\n\
         <blockquote>{hi} <b>Welcome, {user}!</b>\n\
         Manage multi-client voice chats, connect assistants, and tune live audio DSP from one place.</blockquote>\n\n\
         <blockquote expandable>{cpu} <b>{sys_hdr}</b>\n\
         {mic} <b>Mode:</b> <code>{mode}</code>\n\
         {users} <b>Assistants:</b> <code>{assistants} online</code>\n\
         {sparkles} <b>Display:</b> <code>{emode}</code>\n\
         {sliders} <b>Audio DSP:</b> <code>PCM + FFmpeg</code></blockquote>",
        bolt = ctx.icon("BOLT"),
        title = escape_html(&small_caps(bot_name)),
        ver = escape_html(version),
        hi = ctx.icon("SPARKLES"),
        user = escape_html(user_name),
        cpu = ctx.icon("CPU"),
        sys_hdr = small_caps("STATUS"),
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
            RichButton::cb_styled(ctx, Some("KEY"), "Connect", "panel:connect", Some(BtnStyle::Success)),
        ],
        vec![
            RichButton::cb(ctx, Some("SLIDERS"), "DSP Studio", "panel:dsp"),
            RichButton::cb(ctx, Some("INFO"), "Commands", "panel:help"),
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
         {play} <code>/play</code> — Reply to voice/audio/video to stream\n\
         {play} <code>/join [chat_id]</code> — Connect assistants to VC\n\
         {plus} <code>/gcjoin &lt;link|@user&gt;</code> — Join group (public/private)\n\
         {stop} <code>/leave [chat_id]</code> — Disconnect assistants\n\
         {mute} <code>/stop</code> — Stop streams &amp; clean temp files\n\
         {loop_} <code>/loop &lt;on|off&gt;</code> — Toggle continuous replay\n\
         {chat} <code>/dm</code> / <code>/auto</code> — Switch streaming mode</blockquote>\n\n\
         <blockquote expandable>{sliders} <b>{dsp}</b>\n\
         {eq} <code>/dsp</code> — Open interactive DSP Studio\n\
         {star} <code>/preset &lt;clean|bass|max|war|quake|cursed|drive|arena|siren&gt;</code> — Preset\n\
         {bolt_i} <code>/fx &lt;none|warzone|subquake|overdrive|cursed|stadium|siren&gt;</code> — Heavy FX\n\
         {vol} <code>/vol &lt;0.1-100&gt;</code> — Set output gain\n\
         {fire} <code>/bass &lt;0-40&gt;</code> — Set low-shelf bass boost (dB)\n\
         {music} <code>/pitch &lt;normal|demon|chipmunk&gt;</code> — Pitch profile</blockquote>\n\n\
         <blockquote expandable>{gear} <b>{ctrl}</b>\n\
         {settings} <code>/config</code> — Full interactive Control Center\n\
         {diamond} <code>/emoji &lt;auto|premium|standard&gt;</code> — Adaptive emoji mode\n\
         {ping} <code>/stats</code> / <code>/ping</code> — Live latency &amp; system stats\n\
         {user} <code>/id</code> — Your ID, Chat ID &amp; Premium status\n\
         {bcast} <code>/targets</code> / <code>/settarget [chat_id]</code> — Target voice chats</blockquote>\n\n\
         <blockquote expandable>{shield} <b>{admin}</b>\n\
         {key} <code>/connect</code> — Add assistant (Manual / Phone OTP)\n\
         {users} <code>/userbots</code> — Assistant pool, RTT &amp; Logout\n\
         {plus} <code>/addub &lt;session&gt;</code> — Hot-add Pyrogram v2 session\n\
         {trash} <code>/delub &lt;index&gt;</code> — Remove assistant session\n\
         {crown} <code>/sudo</code> — Sudo list, usage &amp; permissions\n\
         {lock} <code>/sudoperms</code> — Configure sudo user permissions</blockquote>",
        info = ctx.icon("INFO"),
        hdr = small_caps("COMMAND REFERENCE"),
        mic = ctx.icon("MIC"),
        vc = small_caps("VOICE CONTROLS"),
        play = ctx.icon("PLAY"),
        stop = ctx.icon("STOP"),
        mute = ctx.icon("MUTE"),
        loop_ = ctx.icon("LOOP"),
        chat = ctx.icon("CHAT"),
        sliders = ctx.icon("SLIDERS"),
        dsp = small_caps("AUDIO DSP"),
        eq = ctx.icon("EQUALIZER"),
        star = ctx.icon("STAR"),
        bolt_i = ctx.icon("BOLT"),
        vol = ctx.icon("VOLUME_UP"),
        fire = ctx.icon("FIRE"),
        music = ctx.icon("MUSIC"),
        gear = ctx.icon("SETTINGS"),
        ctrl = small_caps("PANELS & TELEMETRY"),
        settings = ctx.icon("GEAR"),
        diamond = ctx.icon("DIAMOND"),
        ping = ctx.icon("PING"),
        user = ctx.icon("USER"),
        bcast = ctx.icon("BROADCAST"),
        shield = ctx.icon("SHIELD"),
        admin = small_caps("OWNER CONTROLS"),
        key = ctx.icon("KEY"),
        users = ctx.icon("USERS"),
        plus = ctx.icon("PLUS"),
        trash = ctx.icon("TRASH"),
        crown = ctx.icon("CROWN"),
        lock = ctx.icon("LOCK"),
    );
    let buttons = vec![vec![
        RichButton::cb_styled(ctx, Some("BACK"), "Back", "panel:home", Some(BtnStyle::Primary)),
        RichButton::cb_styled(ctx, Some("KEY"), "Connect", "panel:connect", Some(BtnStyle::Success)),
        RichButton::cb_styled(ctx, Some("CLOSE"), "Close", "panel:close", Some(BtnStyle::Danger)),
    ]];
    RichCard {
        html,
        buttons,
        premium_used: ctx.premium,
    }
}

pub fn build_connect_card(ctx: EmojiCtx) -> RichCard {
    let html = format!(
        "{key} <b>{hdr}</b>\n\n\
         <blockquote>{bolt} Choose how you want to connect an assistant userbot:\n\n\
         {doc} <b>Add Manually</b> — Paste an existing Pyrogram v2 string session.\n\
         {phone} <b>Add by Number</b> — Built-in MTProto sign-in (Phone + OTP + 2FA) directly inside the bot.</blockquote>\n\
         <i>{shield} Owner-only · Private DM only · Sensitive messages are auto-deleted.</i>",
        key = ctx.icon("KEY"),
        hdr = small_caps("CONNECT ASSISTANT"),
        bolt = ctx.icon("BOLT"),
        doc = ctx.icon("BOX"),
        phone = ctx.icon("SEND"),
        shield = ctx.icon("SHIELD"),
    );
    let buttons = vec![
        vec![
            RichButton::cb_styled(ctx, Some("BOX"), "Add Manually", "connect:manual", Some(BtnStyle::Primary)),
            RichButton::cb_styled(ctx, Some("SEND"), "Add by Number", "connect:phone", Some(BtnStyle::Success)),
        ],
        vec![
            RichButton::cb(ctx, Some("USERS"), "Assistants", "panel:userbots"),
            RichButton::cb_styled(ctx, Some("BACK"), "Back", "panel:home", Some(BtnStyle::Danger)),
        ],
    ];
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
    let html = format!(
        "{gear} <b>{hdr}</b>\n\n\
         <blockquote>{mic} <b>Mode:</b> <code>{mode}</code> · <b>Loop:</b> <code>{lp}</code>\n\
         {sliders} <b>DSP Profile:</b> <code>{profile}</code>\n\
         {vol} <b>Stream:</b> <code>{stype}</code> / <code>{qual}</code>\n\
         {sparkles} <b>Display:</b> <code>{emode}</code>\n\
         {users} <b>Assistants:</b> <code>{assistants_online}</code> online · <code>{targets_count}</code> targets</blockquote>",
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
        users = ctx.icon("USERS"),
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
            RichButton::cb_styled(ctx, Some("VOLUME_UP"), "Audio Settings", "panel:audio", Some(BtnStyle::Primary)),
        ],
        vec![
            RichButton::cb_styled(ctx, Some("KEY"), "Connect", "panel:connect", Some(BtnStyle::Success)),
            RichButton::cb(ctx, Some("USERS"), "Assistants", "panel:userbots"),
        ],
        vec![
            RichButton::cb(ctx, Some("BROADCAST"), "Targets", "panel:targets"),
            RichButton::cb_styled(ctx, Some("SHIELD"), "Sudo Access", "panel:sudo_perms", Some(BtnStyle::Primary)),
        ],
        vec![
            RichButton::cb(ctx, Some("PING"), "Telemetry", "panel:ping"),
            RichButton::cb(
                ctx,
                Some("DIAMOND"),
                format!("Display: {}", emoji_mode.label()),
                "set:emoji:cycle",
            ),
        ],
        vec![
            RichButton::cb_styled(ctx, Some("BACK"), "Back", "panel:start", None),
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
         <blockquote>{vol} <b>Volume:</b> <code>{v:.1}x</code>\n\
         {fire} <b>Bass EQ:</b> <code>+{bass} dB</code>\n\
         {mic} <b>Pitch:</b> <code>{pitch}</code>\n\
         {bolt} <b>FX Engine:</b> <code>{fx}</code>\n\
         {check} <b>Compressor:</b> <code>{comp}</code>\n\
         {shield} <b>Brickwall Limiter:</b> <code>{lim}</code>\n\
         {loop_} <b>Echo:</b> <code>{echo}</code></blockquote>\n\
         <i>Active Profile:</i> <b>{prof}</b>",
        sl = ctx.icon("SLIDERS"),
        hdr = small_caps("AUDIO DSP"),
        vol = ctx.icon("VOLUME_UP"),
        v = dsp.volume,
        fire = ctx.icon("FIRE"),
        bass = dsp.bass,
        mic = ctx.icon("MIC"),
        pitch = dsp.pitch.label(),
        bolt = ctx.icon("BOLT"),
        fx = dsp.fx.label(),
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
            RichButton::cb_styled(ctx, Some("BOLT"), "Studio Max", "dsp:preset:max", Some(BtnStyle::Primary)),
        ],
        vec![
            RichButton::cb_styled(ctx, Some("BOLT"), "Warzone", "dsp:preset:war", Some(BtnStyle::Danger)),
            RichButton::cb_styled(ctx, Some("FIRE"), "Subquake", "dsp:preset:quake", Some(BtnStyle::Primary)),
            RichButton::cb_styled(ctx, Some("STAR"), "Cursed", "dsp:preset:cursed", Some(BtnStyle::Danger)),
        ],
        vec![
            RichButton::cb(ctx, Some("VOLUME_DOWN"), "Vol 1x", "dsp:vol:1"),
            RichButton::cb(ctx, Some("VOLUME_UP"), "Vol 10x", "dsp:vol:10"),
            RichButton::cb(ctx, Some("FIRE"), "Vol 25x", "dsp:vol:25"),
        ],
        vec![
            RichButton::cb(ctx, Some("MUSIC"), "Bass 0", "dsp:bass:0"),
            RichButton::cb(ctx, Some("FIRE"), "Bass 20", "dsp:bass:20"),
            RichButton::cb(ctx, Some("BOLT"), "Bass 40", "dsp:bass:40"),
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
            RichButton::cb_styled(
                ctx,
                Some("BOLT"),
                format!("FX: {}", dsp.fx.label()),
                "dsp:fx:cycle",
                if dsp.fx != crate::config::FxMode::None {
                    Some(BtnStyle::Danger)
                } else {
                    None
                },
            ),
        ],
        vec![
            RichButton::cb(ctx, Some("REFRESH"), "Reset", "dsp:reset"),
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
         <blockquote>{music} <b>Stream Type:</b> <code>{st}</code>\n\
         {star} <b>Quality Tier:</b> <code>{q}</code>\n\
         {shield} <b>Noise Suppression:</b> <code>{ns}</code>\n\
         {loop_} <b>Auto Loop:</b> <code>{lp}</code></blockquote>",
        vol = ctx.icon("VOLUME_UP"),
        hdr = small_caps("AUDIO SETTINGS"),
        music = ctx.icon("MUSIC"),
        st = escape_html(&call.stream_type.to_ascii_uppercase()),
        star = ctx.icon("STAR"),
        q = escape_html(&call.quality.to_ascii_uppercase()),
        shield = ctx.icon("SHIELD"),
        loop_ = ctx.icon("LOOP"),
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
    let html = format!(
        "{ping} <b>{hdr}</b>\n\n\
         <blockquote>{bolt} <b>Bot MTProto RTT:</b> <code>{bot_rtt_ms} ms</code>\n\
         {db} <b>MongoDB Ping:</b> <code>{db_rtt_ms} ms</code>\n\
         {users} <b>Assistants Online:</b> <code>{assistants_online}</code>\n\
         {mic} <b>Active Streams:</b> <code>{active_calls}</code> · <b>Targets:</b> <code>{targets_count}</code>\n\
         {crown} <b>Sudo Users:</b> <code>{sudo_count}</code>\n\
         {cpu} <b>RAM Usage:</b> <code>{mem_used_mb} MB</code>\n\
         {timer} <b>Uptime:</b> <code>{hrs}h {mins}m {secs}s</code></blockquote>",
        ping = ctx.icon("PING"),
        hdr = small_caps("LIVE TELEMETRY"),
        bolt = ctx.icon("BOLT"),
        db = ctx.icon("DB"),
        users = ctx.icon("USERS"),
        mic = ctx.icon("MIC"),
        crown = ctx.icon("CROWN"),
        cpu = ctx.icon("CPU"),
        timer = ctx.icon("TIMER"),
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

/// Render the assistant pool panel with per-assistant tap-to-Logout buttons and a Connect button.
pub fn build_userbots_card(
    ctx: EmojiCtx,
    summaries: &[(usize, u64, u8, u64, bool)],
) -> RichCard {
    let body = if summaries.is_empty() {
        format!(
            "{} <i>No assistant sessions connected yet. Tap <b>Connect</b> below to add one.</i>",
            ctx.icon("INFO")
        )
    } else {
        summaries
            .iter()
            .map(|(idx, uid, dc, rtt, ok)| {
                let st = if *ok {
                    format!("{} ONLINE", ctx.icon("CHECK"))
                } else {
                    format!("{} OFFLINE", ctx.icon("WARN"))
                };
                format!(
                    "{st} <b>#{idx}</b> · DC{dc} · id <code>{uid}</code> · <code>{rtt} ms</code>"
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    let html = format!(
        "{users} <b>{hdr}</b>\n\n<blockquote>{body}</blockquote>",
        users = ctx.icon("USERS"),
        hdr = small_caps("ASSISTANT POOL"),
    );

    let mut buttons: Keyboard = Vec::new();
    for (idx, uid, _, _, _) in summaries {
        buttons.push(vec![RichButton::cb_styled(
            ctx,
            Some("TRASH"),
            format!("Logout #{idx} ({uid})"),
            format!("ub:logout:{idx}"),
            Some(BtnStyle::Danger),
        )]);
    }
    buttons.push(vec![
        RichButton::cb_styled(ctx, Some("KEY"), "Connect", "panel:connect", Some(BtnStyle::Success)),
        RichButton::cb_styled(ctx, Some("REFRESH"), "Refresh", "panel:userbots", Some(BtnStyle::Primary)),
    ]);
    buttons.push(vec![RichButton::cb_styled(
        ctx,
        Some("BACK"),
        "Back",
        "panel:home",
        None,
    )]);

    RichCard {
        html,
        buttons,
        premium_used: ctx.premium,
    }
}

/// Interactive Target Voice Chats panel (Add, Set Active, Join, Leave, Delete).
pub fn build_targets_card(ctx: EmojiCtx, targets: &[i64]) -> RichCard {
    let body = if targets.is_empty() {
        format!(
            "{} <i>No target voice chats saved yet. Tap <b>Add Target</b> below or run <code>/settarget -100...</code>.</i>",
            ctx.icon("INFO")
        )
    } else {
        targets
            .iter()
            .enumerate()
            .map(|(i, cid)| {
                if i == 0 {
                    format!("{} <code>{cid}</code> <b>(Active)</b>", ctx.icon("CHECK"))
                } else {
                    format!("{} <code>{cid}</code>", ctx.icon("DOT_WHITE"))
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    let html = format!(
        "{bcast} <b>{hdr}</b>\n\n<blockquote>{body}</blockquote>",
        bcast = ctx.icon("BROADCAST"),
        hdr = small_caps("TARGET CHATS"),
    );

    let mut buttons: Keyboard = Vec::new();
    for (i, cid) in targets.iter().take(6).enumerate() {
        if i == 0 {
            buttons.push(vec![
                RichButton::cb_styled(ctx, Some("PLAY"), format!("Join {cid}"), format!("tgt:join:{cid}"), Some(BtnStyle::Success)),
                RichButton::cb_styled(ctx, Some("STOP"), "Leave", format!("tgt:leave:{cid}"), Some(BtnStyle::Danger)),
                RichButton::cb(ctx, Some("TRASH"), "Remove", format!("tgt:del:{cid}")),
            ]);
        } else {
            buttons.push(vec![
                RichButton::cb_styled(ctx, Some("CHECK"), format!("Use {cid}"), format!("tgt:use:{cid}"), Some(BtnStyle::Primary)),
                RichButton::cb(ctx, Some("TRASH"), "Remove", format!("tgt:del:{cid}")),
            ]);
        }
    }
    buttons.push(vec![
        RichButton::cb_styled(ctx, Some("PLUS"), "Add Target", "tgt:add", Some(BtnStyle::Success)),
        RichButton::cb(ctx, Some("REFRESH"), "Refresh", "panel:targets"),
    ]);
    buttons.push(vec![RichButton::cb_styled(
        ctx,
        Some("BACK"),
        "Back",
        "panel:home",
        Some(BtnStyle::Primary),
    )]);

    RichCard {
        html,
        buttons,
        premium_used: ctx.premium,
    }
}

/// Separate Owner-only panel to configure what sudo users are allowed to access.
pub fn build_sudo_perms_card(ctx: EmojiCtx, perms: &SudoPerms, sudo_count: usize) -> RichCard {
    let badge = |b: bool| if b { "ON" } else { "OFF" };
    let st = |b: bool| if b { Some(BtnStyle::Success) } else { None };
    let html = format!(
        "{shield} <b>{hdr}</b>\n\n\
         <blockquote>{crown} <b>Sudo Users:</b> <code>{sudo_count}</code> · <b>Enabled:</b> <code>{}/5</code>\n\n\
         {mic} <b>Voice Control:</b> <code>{v}</code> (join/leave/stop/loop/dm)\n\
         {sliders} <b>Audio DSP:</b> <code>{d}</code> (dsp/preset/vol/bass/pitch)\n\
         {gear} <b>Settings &amp; UI:</b> <code>{s}</code> (config/emoji/audio)\n\
         {bcast} <b>Targets:</b> <code>{t}</code> (/targets)\n\
         {key} <b>Connect &amp; Sessions:</b> <code>{c}</code> (connect/addub/logout)</blockquote>\n\
         <i>{lock} Owner always retains full access.</i>",
        perms.enabled_count(),
        shield = ctx.icon("SHIELD"),
        hdr = small_caps("SUDO PERMISSIONS"),
        crown = ctx.icon("CROWN"),
        mic = ctx.icon("MIC"),
        v = badge(perms.voice),
        sliders = ctx.icon("SLIDERS"),
        d = badge(perms.dsp),
        gear = ctx.icon("SETTINGS"),
        s = badge(perms.settings),
        bcast = ctx.icon("BROADCAST"),
        t = badge(perms.targets),
        key = ctx.icon("KEY"),
        c = badge(perms.connect),
        lock = ctx.icon("LOCK"),
    );

    let buttons = vec![
        vec![
            RichButton::cb_styled(ctx, Some("MIC"), format!("Voice: {}", badge(perms.voice)), "sp:toggle:voice", st(perms.voice)),
            RichButton::cb_styled(ctx, Some("SLIDERS"), format!("DSP: {}", badge(perms.dsp)), "sp:toggle:dsp", st(perms.dsp)),
        ],
        vec![
            RichButton::cb_styled(ctx, Some("SETTINGS"), format!("Settings: {}", badge(perms.settings)), "sp:toggle:settings", st(perms.settings)),
            RichButton::cb_styled(ctx, Some("BROADCAST"), format!("Targets: {}", badge(perms.targets)), "sp:toggle:targets", st(perms.targets)),
        ],
        vec![RichButton::cb_styled(
            ctx,
            Some("KEY"),
            format!("Connect & Sessions: {}", badge(perms.connect)),
            "sp:toggle:connect",
            st(perms.connect),
        )],
        vec![
            RichButton::cb_styled(ctx, Some("CHECK"), "Allow All", "sp:all:on", Some(BtnStyle::Success)),
            RichButton::cb_styled(ctx, Some("CLOSE"), "Revoke All", "sp:all:off", Some(BtnStyle::Danger)),
        ],
        vec![RichButton::cb_styled(ctx, Some("BACK"), "Back", "panel:home", Some(BtnStyle::Primary))],
    ];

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
    fn help_card_contains_premium_emojis_when_enabled() {
        let p = build_help_card(EmojiCtx::new(true));
        let n = build_help_card(EmojiCtx::new(false));
        assert!(p.html.matches("<tg-emoji ").count() >= 15);
        assert!(!n.html.contains("<tg-emoji "));
    }

    #[test]
    fn userbots_card_renders_logout_buttons() {
        let card = build_userbots_card(EmojiCtx::new(true), &[(1, 8841584931, 5, 4, true)]);
        assert_eq!(card.buttons[0][0].callback_data.as_deref(), Some("ub:logout:1"));
        assert_eq!(card.buttons[0][0].style, Some(BtnStyle::Danger));
    }

    #[test]
    fn normal_user_card_has_zero_custom_emoji_ids() {
        let card = build_start_card(
            EmojiCtx::new(false),
            "VCFighter",
            "0.2.0",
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
    fn connect_card_has_manual_and_phone_buttons() {
        let card = build_connect_card(EmojiCtx::new(true));
        assert_eq!(card.buttons[0][0].callback_data.as_deref(), Some("connect:manual"));
        assert_eq!(card.buttons[0][1].callback_data.as_deref(), Some("connect:phone"));
    }
}
