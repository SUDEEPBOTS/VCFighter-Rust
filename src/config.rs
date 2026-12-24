//! Typed environment configuration and shared audio/UI enums for VCFighter-Rust.

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use std::env;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StreamMode {
    Dm,
    Auto,
}

impl StreamMode {
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" => Self::Auto,
            _ => Self::Dm,
        }
    }
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Dm => "dm",
            Self::Auto => "auto",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EmojiMode {
    /// Automatically render Premium custom emojis for Telegram Premium users,
    /// and standard Unicode emojis for normal users.
    Auto,
    /// Force custom emojis (falls back automatically if Telegram rejects them).
    Premium,
    /// Always use standard Unicode emojis.
    Standard,
}

impl EmojiMode {
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "premium" | "custom" => Self::Premium,
            "standard" | "normal" | "plain" => Self::Standard,
            _ => Self::Auto,
        }
    }
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Premium => "premium",
            Self::Standard => "standard",
        }
    }
    pub fn label(&self) -> &'static str {
        match self {
            Self::Auto => "Auto (Smart)",
            Self::Premium => "Force Premium",
            Self::Standard => "Standard",
        }
    }
    pub fn next(&self) -> Self {
        match self {
            Self::Auto => Self::Premium,
            Self::Premium => Self::Standard,
            Self::Standard => Self::Auto,
        }
    }
    pub fn should_use_premium(&self, user_is_premium: bool) -> bool {
        match self {
            Self::Auto => user_is_premium,
            Self::Premium => true,
            Self::Standard => false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PitchMode {
    Normal,
    Demon,
    Chipmunk,
}

impl PitchMode {
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "demon" | "low" | "deep" => Self::Demon,
            "chipmunk" | "high" => Self::Chipmunk,
            _ => Self::Normal,
        }
    }
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Demon => "demon",
            Self::Chipmunk => "chipmunk",
        }
    }
    pub fn factor(&self) -> f32 {
        match self {
            Self::Normal => 1.0,
            Self::Demon => 0.7,
            Self::Chipmunk => 1.6,
        }
    }
    pub fn label(&self) -> &'static str {
        match self {
            Self::Normal => "Normal (1.0x)",
            Self::Demon => "Deep (0.7x)",
            Self::Chipmunk => "High (1.6x)",
        }
    }
    pub fn next(&self) -> Self {
        match self {
            Self::Normal => Self::Demon,
            Self::Demon => Self::Chipmunk,
            Self::Chipmunk => Self::Normal,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FxMode {
    #[default]
    None,
    Warzone,
    Subquake,
    Overdrive,
    Cursed,
    Stadium,
    Siren,
}

impl FxMode {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "none" | "off" | "clean" => Some(Self::None),
            "warzone" | "war" | "loud" | "raid" => Some(Self::Warzone),
            "subquake" | "quake" | "earth" | "sub" => Some(Self::Subquake),
            "overdrive" | "drive" | "clip" => Some(Self::Overdrive),
            "cursed" | "bitcrush" | "horror" => Some(Self::Cursed),
            "stadium" | "arena" | "hall" => Some(Self::Stadium),
            "siren" | "chaos" | "wobble" => Some(Self::Siren),
            _ => None,
        }
    }
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Warzone => "warzone",
            Self::Subquake => "subquake",
            Self::Overdrive => "overdrive",
            Self::Cursed => "cursed",
            Self::Stadium => "stadium",
            Self::Siren => "siren",
        }
    }
    pub fn label(&self) -> &'static str {
        match self {
            Self::None => "Off",
            Self::Warzone => "Warzone",
            Self::Subquake => "Subquake",
            Self::Overdrive => "Overdrive",
            Self::Cursed => "Cursed",
            Self::Stadium => "Stadium",
            Self::Siren => "Siren",
        }
    }
    pub fn next(&self) -> Self {
        match self {
            Self::None => Self::Warzone,
            Self::Warzone => Self::Subquake,
            Self::Subquake => Self::Overdrive,
            Self::Overdrive => Self::Cursed,
            Self::Cursed => Self::Stadium,
            Self::Stadium => Self::Siren,
            Self::Siren => Self::None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DspSettings {
    pub volume: f32,
    pub compressor: bool,
    pub limiter: bool,
    pub bass: i32,
    pub pitch: PitchMode,
    pub echo: bool,
    #[serde(default)]
    pub fx: FxMode,
}

impl Default for DspSettings {
    fn default() -> Self {
        Self {
            volume: 1.0,
            compressor: false,
            limiter: false,
            bass: 0,
            pitch: PitchMode::Normal,
            echo: false,
            fx: FxMode::None,
        }
    }
}

impl DspSettings {
    pub fn is_clean(&self) -> bool {
        (self.volume - 1.0).abs() < 0.01
            && !self.compressor
            && !self.limiter
            && self.bass == 0
            && self.pitch == PitchMode::Normal
            && !self.echo
            && self.fx == FxMode::None
    }

    pub fn profile_name(&self) -> &'static str {
        if self.is_clean() {
            "Clean (Bypass)"
        } else if self.fx != FxMode::None {
            match self.fx {
                FxMode::Warzone => "Warzone MAX",
                FxMode::Subquake => "Subquake",
                FxMode::Overdrive => "Overdrive",
                FxMode::Cursed => "Cursed Demon",
                FxMode::Stadium => "Stadium Hall",
                FxMode::Siren => "Siren Chaos",
                FxMode::None => "Custom DSP",
            }
        } else if self.volume >= 10.0 && self.compressor && self.limiter && self.bass >= 30 {
            "Studio Max"
        } else if self.bass >= 15 && !self.echo && self.pitch == PitchMode::Normal {
            "Bass Boost"
        } else if self.pitch == PitchMode::Demon && self.echo {
            "Deep Reverb"
        } else if self.pitch == PitchMode::Chipmunk {
            "High Pitch"
        } else {
            "Custom DSP"
        }
    }

    /// Apply a named preset (`clean`, `bass`, `max`, `war`, `quake`, `cursed`, `arena`, `siren`, `drive`, `deep`, `high`).
    pub fn from_preset(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "clean" | "reset" | "normal" => Some(Self::default()),
            "bass" | "boost" => Some(Self {
                volume: 2.5,
                compressor: true,
                limiter: true,
                bass: 24,
                pitch: PitchMode::Normal,
                echo: false,
                fx: FxMode::None,
            }),
            "max" | "studio" => Some(Self {
                volume: 12.0,
                compressor: true,
                limiter: true,
                bass: 30,
                pitch: PitchMode::Normal,
                echo: false,
                fx: FxMode::None,
            }),
            "war" | "warzone" | "raid" | "loud" => Some(Self {
                volume: 20.0,
                compressor: true,
                limiter: true,
                bass: 30,
                pitch: PitchMode::Normal,
                echo: false,
                fx: FxMode::Warzone,
            }),
            "quake" | "subquake" | "earth" | "sub" => Some(Self {
                volume: 10.0,
                compressor: true,
                limiter: true,
                bass: 40,
                pitch: PitchMode::Normal,
                echo: false,
                fx: FxMode::Subquake,
            }),
            "drive" | "overdrive" | "clip" => Some(Self {
                volume: 8.0,
                compressor: true,
                limiter: true,
                bass: 18,
                pitch: PitchMode::Normal,
                echo: false,
                fx: FxMode::Overdrive,
            }),
            "cursed" | "horror" | "bitcrush" => Some(Self {
                volume: 12.0,
                compressor: true,
                limiter: true,
                bass: 20,
                pitch: PitchMode::Demon,
                echo: true,
                fx: FxMode::Cursed,
            }),
            "arena" | "stadium" | "hall" => Some(Self {
                volume: 8.0,
                compressor: true,
                limiter: true,
                bass: 18,
                pitch: PitchMode::Normal,
                echo: true,
                fx: FxMode::Stadium,
            }),
            "siren" | "chaos" | "wobble" => Some(Self {
                volume: 10.0,
                compressor: true,
                limiter: true,
                bass: 15,
                pitch: PitchMode::Normal,
                echo: false,
                fx: FxMode::Siren,
            }),
            "deep" | "demon" | "reverb" => Some(Self {
                volume: 2.0,
                compressor: true,
                limiter: true,
                bass: 14,
                pitch: PitchMode::Demon,
                echo: true,
                fx: FxMode::None,
            }),
            "high" | "chipmunk" => Some(Self {
                volume: 1.5,
                compressor: false,
                limiter: true,
                bass: 0,
                pitch: PitchMode::Chipmunk,
                echo: false,
                fx: FxMode::None,
            }),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Perm {
    Voice,
    Dsp,
    Settings,
    Targets,
    Connect,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SudoPerms {
    /// `/join`, `/leave`, `/stop`, `/loop`, `/dm`, `/auto`, DM audio streaming.
    pub voice: bool,
    /// `/dsp`, `/preset`, `/vol`, `/bass`, `/pitch`, DSP Studio panel.
    pub dsp: bool,
    /// `/config`, `/settings`, `/emoji`, Audio Settings panel.
    pub settings: bool,
    /// `/targets` saved target list.
    pub targets: bool,
    /// `/connect`, `/addub`, `/delub`, `/userbots`, assistant logout (off by default).
    pub connect: bool,
}

impl Default for SudoPerms {
    fn default() -> Self {
        Self {
            voice: true,
            dsp: true,
            settings: true,
            targets: true,
            connect: false,
        }
    }
}

impl SudoPerms {
    pub fn allows(&self, perm: Perm) -> bool {
        match perm {
            Perm::Voice => self.voice,
            Perm::Dsp => self.dsp,
            Perm::Settings => self.settings,
            Perm::Targets => self.targets,
            Perm::Connect => self.connect,
        }
    }

    pub fn set_all(&mut self, enabled: bool) {
        self.voice = enabled;
        self.dsp = enabled;
        self.settings = enabled;
        self.targets = enabled;
        self.connect = enabled;
    }

    pub fn enabled_count(&self) -> usize {
        [self.voice, self.dsp, self.settings, self.targets, self.connect]
            .into_iter()
            .filter(|b| *b)
            .count()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CallSettings {
    pub stream_type: String,
    pub quality: String,
    pub noise_suppression: bool,
    pub loop_enabled: bool,
}

impl Default for CallSettings {
    fn default() -> Self {
        Self {
            stream_type: "audio".to_string(),
            quality: "medium".to_string(),
            noise_suppression: false,
            loop_enabled: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct AppConfig {
    pub api_id: i32,
    pub api_hash: String,
    pub bot_token: String,
    pub mongo_uri: String,
    pub db_name: String,
    pub owner_id: i64,
    pub sudo_users: Vec<i64>,
    pub log_channel: i64,
    pub startup_sessions: Vec<String>,
    pub default_mode: StreamMode,
    pub default_emoji_mode: EmojiMode,
    pub default_call: CallSettings,
    pub default_dsp: DspSettings,
    pub recordings_dir: String,
    pub max_recording_age_sec: i64,
    pub bot_name: String,
    pub bot_version: String,
    pub support_url: String,
    pub source_url: String,
    pub port: u16,
}

impl AppConfig {
    pub fn from_env() -> Result<Self> {
        let api_id: i32 = req_env("API_ID")?
            .parse()
            .map_err(|_| anyhow::anyhow!("API_ID must be a valid integer"))?;
        let api_hash = req_env("API_HASH")?;
        let bot_token = req_env("BOT_TOKEN")?;
        let mongo_uri = req_env("MONGO_URI")?;
        let owner_id: i64 = req_env("OWNER_ID")?
            .parse()
            .map_err(|_| anyhow::anyhow!("OWNER_ID must be a valid integer"))?;

        let db_name = opt_env("DB_NAME", "vcfighter");
        let sudo_users = opt_env("SUDO_USERS", "")
            .split(',')
            .filter_map(|s| s.trim().parse::<i64>().ok())
            .collect();
        let log_channel = opt_env("LOG_CHANNEL", "0").parse::<i64>().unwrap_or(0);
        let startup_sessions = opt_env("STARTUP_SESSIONS", "")
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();

        let default_mode = StreamMode::parse(&opt_env("DEFAULT_MODE", "dm"));
        let default_emoji_mode = EmojiMode::parse(&opt_env("DEFAULT_EMOJI_MODE", "premium"));

        let default_call = CallSettings {
            stream_type: opt_env("DEFAULT_STREAM_TYPE", "audio").to_ascii_lowercase(),
            quality: opt_env("DEFAULT_QUALITY", "medium").to_ascii_lowercase(),
            noise_suppression: parse_bool(&opt_env("DEFAULT_NOISE_SUPPRESSION", "false")),
            loop_enabled: parse_bool(&opt_env("DEFAULT_LOOP", "false")),
        };

        let default_dsp = DspSettings {
            volume: opt_env("DEFAULT_VOLUME", "1.0")
                .parse::<f32>()
                .unwrap_or(1.0)
                .clamp(0.1, 100.0),
            compressor: parse_bool(&opt_env("DEFAULT_COMPRESSOR", "false")),
            limiter: parse_bool(&opt_env("DEFAULT_LIMITER", "false")),
            bass: opt_env("DEFAULT_BASS", "0")
                .parse::<i32>()
                .unwrap_or(0)
                .clamp(0, 40),
            pitch: PitchMode::parse(&opt_env("DEFAULT_PITCH", "normal")),
            echo: parse_bool(&opt_env("DEFAULT_ECHO", "false")),
            fx: FxMode::parse(&opt_env("DEFAULT_FX", "none")).unwrap_or(FxMode::None),
        };

        let port = opt_env("PORT", "8080").parse::<u16>().unwrap_or(8080);

        Ok(Self {
            api_id,
            api_hash,
            bot_token,
            mongo_uri,
            db_name,
            owner_id,
            sudo_users,
            log_channel,
            startup_sessions,
            default_mode,
            default_emoji_mode,
            default_call,
            default_dsp,
            recordings_dir: opt_env("RECORDINGS_DIR", "recordings"),
            max_recording_age_sec: opt_env("MAX_RECORDING_AGE", "3600")
                .parse::<i64>()
                .unwrap_or(3600),
            bot_name: opt_env("BOT_NAME", "VCFighter"),
            bot_version: opt_env("BOT_VERSION", env!("CARGO_PKG_VERSION")),
            support_url: opt_env("SUPPORT_URL", "https://t.me/heartstealer_x"),
            source_url: opt_env(
                "SOURCE_URL",
                "https://github.com/SUDEEPBOTS/VCFighter-Rust",
            ),
            port,
        })
    }
}

fn req_env(key: &str) -> Result<String> {
    match env::var(key) {
        Ok(v) if !v.trim().is_empty() => Ok(v.trim().to_string()),
        _ => bail!("Missing required environment variable: {key}"),
    }
}

fn opt_env(key: &str, default: &str) -> String {
    match env::var(key) {
        Ok(v) if !v.trim().is_empty() => v.trim().to_string(),
        _ => default.to_string(),
    }
}

fn parse_bool(s: &str) -> bool {
    matches!(
        s.trim().to_ascii_lowercase().as_str(),
        "true" | "1" | "yes" | "on"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emoji_mode_resolution() {
        assert!(EmojiMode::Auto.should_use_premium(true));
        assert!(!EmojiMode::Auto.should_use_premium(false));
        assert!(EmojiMode::Premium.should_use_premium(false));
        assert!(!EmojiMode::Standard.should_use_premium(true));
    }

    #[test]
    fn dsp_clean_and_presets() {
        let d = DspSettings::default();
        assert!(d.is_clean());
        assert_eq!(d.profile_name(), "Clean (Bypass)");

        let bass = DspSettings::from_preset("bass").unwrap();
        assert_eq!(bass.profile_name(), "Bass Boost");

        let max = DspSettings::from_preset("max").unwrap();
        assert_eq!(max.profile_name(), "Studio Max");

        let deep = DspSettings::from_preset("deep").unwrap();
        assert_eq!(deep.profile_name(), "Deep Reverb");

        let war = DspSettings::from_preset("war").unwrap();
        assert_eq!(war.profile_name(), "Warzone MAX");
        assert_eq!(war.fx, FxMode::Warzone);

        let cursed = DspSettings::from_preset("cursed").unwrap();
        assert_eq!(cursed.profile_name(), "Cursed Demon");

        assert!(DspSettings::from_preset("unknown").is_none());
    }

    #[test]
    fn sudo_perms_defaults_and_all_toggle() {
        let mut p = SudoPerms::default();
        assert!(p.allows(Perm::Voice));
        assert!(p.allows(Perm::Dsp));
        assert!(!p.allows(Perm::Connect));
        assert_eq!(p.enabled_count(), 4);

        p.set_all(true);
        assert!(p.allows(Perm::Connect));
        assert_eq!(p.enabled_count(), 5);

        p.set_all(false);
        assert!(!p.allows(Perm::Voice));
        assert_eq!(p.enabled_count(), 0);
    }
}
