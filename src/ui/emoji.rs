//! Adaptive Telegram Premium Custom Emoji registry combining three curated packs:
//! - `Musiciconis` (audio, controls, UI icons)
//! - `StatusPackNew` (status badges, settings, mic, alerts, fire)
//! - `SoLo_HaMiD` (bolts, sparkles, locks, chat, stop)
//!
//! Automatically renders `<tg-emoji emoji-id="...">fallback</tg-emoji>` when the user
//! has Telegram Premium (or `EmojiMode::Premium`), and clean standard Unicode emojis
//! for normal users (or `EmojiMode::Standard`).

use once_cell::sync::Lazy;
use std::collections::HashMap;

#[derive(Debug, Clone, Copy)]
pub struct EmojiEntry {
    pub id: &'static str,
    pub fallback: &'static str,
    pub pack: &'static str,
}

/// Verified Telegram custom emoji IDs fetched directly from the 3 configured packs.
pub static EMOJI_MAP: Lazy<HashMap<&'static str, EmojiEntry>> = Lazy::new(|| {
    let mut m = HashMap::with_capacity(64);
    let mut ins = |k: &'static str, id: &'static str, fallback: &'static str, pack: &'static str| {
        m.insert(k, EmojiEntry { id, fallback, pack });
    };

    // ── SoLo_HaMiD pack ───────────────────────────────────────────
    ins("BOLT", "5085022089103016925", "⚡", "SoLo_HaMiD");
    ins("SPARKLES", "5104960787579929462", "✨", "SoLo_HaMiD");
    ins("STOP", "5134537521518085000", "⏹", "SoLo_HaMiD");
    ins("SETTINGS", "4904936030232117798", "⚙️", "SoLo_HaMiD");
    ins("CHAT", "5116468787377341336", "💬", "SoLo_HaMiD");
    ins("LOCK", "4904500559203009298", "🔒", "SoLo_HaMiD");
    ins("HEART_ALT", "5100657930429006538", "♥️", "SoLo_HaMiD");
    ins("CHECK_ALT", "5084979757905347540", "✅", "SoLo_HaMiD");
    ins("BATTERY_LOW", "5084813564145828384", "🪫", "SoLo_HaMiD");

    // ── StatusPackNew pack ────────────────────────────────────────
    ins("CHECK", "5406690851533370477", "✅", "StatusPackNew");
    ins("WARN", "5408943604829794451", "⚠️", "StatusPackNew");
    ins("MIC", "5409119256107297715", "🎤", "StatusPackNew");
    ins("MUTE", "5406742103378115459", "🔇", "StatusPackNew");
    ins("MUSIC", "5409025823388741707", "🎵", "StatusPackNew");
    ins("FIRE", "5409127373595487294", "🔥", "StatusPackNew");
    ins("STAR", "5409271925014801629", "🌟", "StatusPackNew");
    ins("REFRESH", "5408891085969700325", "🔄", "StatusPackNew");
    ins("USER", "5408846628763217930", "👤", "StatusPackNew");
    ins("UNLOCK", "5409320020058584473", "🔓", "StatusPackNew");
    ins("TRASH", "5408832111773757273", "🗑", "StatusPackNew");
    ins("GEAR", "5408910121264756249", "⚙", "StatusPackNew");
    ins("SEND", "5409218053240008318", "✈️", "StatusPackNew");
    ins("UPLOAD", "5408830295002593386", "📤", "StatusPackNew");
    ins("BATTERY", "5409166771330494453", "🔋", "StatusPackNew");
    ins("BELL_OFF", "5409380965644514142", "🔕", "StatusPackNew");
    ins("NEW", "5409344230789232321", "🆕", "StatusPackNew");
    ins("PLUS", "5408947088048271132", "➕", "StatusPackNew");
    ins("BOX", "5409380072291316349", "📦", "StatusPackNew");
    ins("DOT_WHITE", "5409037625958872144", "⚪️", "StatusPackNew");

    // ── Musiciconis pack ──────────────────────────────────────────
    ins("PLAY", "6066663132623807248", "▶️", "Musiciconis");
    ins("PAUSE", "6066418362437608659", "⏸️", "Musiciconis");
    ins("HEADPHONES", "6069022186360807592", "🎧", "Musiciconis");
    ins("VOLUME_UP", "6069033293146235233", "🔊", "Musiciconis");
    ins("VOLUME_DOWN", "6066517610541883855", "🔉", "Musiciconis");
    ins("SLIDERS", "6068611501587964858", "🎚️", "Musiciconis");
    ins("EQUALIZER", "6066421922965496337", "📊", "Musiciconis");
    ins("VIDEO", "6066909517717709517", "🎬", "Musiciconis");
    ins("LOOP", "6066811193031402055", "🔁", "Musiciconis");
    ins("CLOSE", "6066466053754463286", "❌", "Musiciconis");
    ins("SEARCH", "6066390569704240313", "🔎", "Musiciconis");
    ins("BACK", "6066773689376974660", "⬅️", "Musiciconis");
    ins("NEXT", "6068977707679491244", "➡️", "Musiciconis");
    ins("BOT", "6066465456754009142", "🤖", "Musiciconis");
    ins("USERS", "6069153556525490415", "👥", "Musiciconis");
    ins("MEGAPHONE", "6066739479962462015", "📣", "Musiciconis");
    ins("BROADCAST", "6066731577222636252", "📡", "Musiciconis");
    ins("INFO", "6066810230958727559", "ℹ️", "Musiciconis");
    ins("CROWN", "6066440932490748910", "👑", "Musiciconis");
    ins("SHIELD", "6069034461377341161", "🛡️", "Musiciconis");
    ins("DIAMOND", "6066369953861217466", "💎", "Musiciconis");
    ins("TIMER", "6068633259892285750", "⏱️", "Musiciconis");
    ins("STATS", "6068970977465738321", "📊", "Musiciconis");
    ins("CPU", "6066457717222940664", "🖥️", "Musiciconis");
    ins("DB", "6066620191540781859", "💾", "Musiciconis");
    ins("PING", "6066539334486466977", "📶", "Musiciconis");
    ins("POWER", "6069089677476898273", "⏻", "Musiciconis");
    ins("HEART", "6066733492778049530", "❤️", "Musiciconis");
    ins("VERIFIED", "6068908631720468739", "✅", "Musiciconis");
    ins("KEY", "6066687386304128094", "🔑", "Musiciconis");
    ins("OK_CHECK", "6066673363235906350", "✅", "Musiciconis");

    m
});

/// Adaptive emoji renderer tied to a single message/user context.
#[derive(Debug, Clone, Copy)]
pub struct EmojiCtx {
    pub premium: bool,
}

impl EmojiCtx {
    pub const fn new(premium: bool) -> Self {
        Self { premium }
    }

    /// Render a Telegram HTML custom emoji tag if `premium == true`,
    /// otherwise return the clean Unicode fallback emoji.
    pub fn icon(&self, key: &str) -> String {
        match EMOJI_MAP.get(key) {
            Some(entry) if self.premium => {
                format!(
                    "<tg-emoji emoji-id=\"{}\">{}</tg-emoji>",
                    entry.id, entry.fallback
                )
            }
            Some(entry) => entry.fallback.to_string(),
            None => "•".to_string(),
        }
    }

    /// Return raw `custom_emoji_id` for Telegram Bot API inline button icons
    /// ONLY when `premium == true`.
    pub fn button_id(&self, key: &str) -> Option<&'static str> {
        if self.premium {
            EMOJI_MAP.get(key).map(|e| e.id)
        } else {
            None
        }
    }

    /// Return plain Unicode fallback emoji regardless of Premium status.
    pub fn fallback(key: &str) -> &'static str {
        EMOJI_MAP.get(key).map(|e| e.fallback).unwrap_or("•")
    }
}

/// Escape HTML special characters for Telegram `HTML` parse mode.
pub fn escape_html(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Convert ASCII letters into clean small-caps Unicode styling.
pub fn small_caps(input: &str) -> String {
    input
        .chars()
        .map(|c| match c.to_ascii_lowercase() {
            'a' => 'ᴀ',
            'b' => 'ʙ',
            'c' => 'ᴄ',
            'd' => 'ᴅ',
            'e' => 'ᴇ',
            'f' => 'ꜰ',
            'g' => 'ɢ',
            'h' => 'ʜ',
            'i' => 'ɪ',
            'j' => 'ᴊ',
            'k' => 'ᴋ',
            'l' => 'ʟ',
            'm' => 'ᴍ',
            'n' => 'ɴ',
            'o' => 'ᴏ',
            'p' => 'ᴘ',
            'q' => 'ǫ',
            'r' => 'ʀ',
            's' => 's',
            't' => 'ᴛ',
            'u' => 'ᴜ',
            'v' => 'ᴠ',
            'w' => 'ᴡ',
            'x' => 'x',
            'y' => 'ʏ',
            'z' => 'ᴢ',
            _ => c,
        })
        .collect()
}

/// Count registered emojis per pack for tests/diagnostics.
#[allow(dead_code)]
pub fn pack_counts() -> (usize, usize, usize) {
    let mut music = 0;
    let mut status = 0;
    let mut solo = 0;
    for e in EMOJI_MAP.values() {
        match e.pack {
            "Musiciconis" => music += 1,
            "StatusPackNew" => status += 1,
            "SoLo_HaMiD" => solo += 1,
            _ => {}
        }
    }
    (music, status, solo)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adaptive_emoji_switches_cleanly() {
        let prem = EmojiCtx::new(true);
        let norm = EmojiCtx::new(false);

        let p = prem.icon("BOLT");
        assert!(p.contains("<tg-emoji emoji-id=\"5085022089103016925\">"));
        assert_eq!(norm.icon("BOLT"), "⚡");
        assert!(prem.button_id("MIC").is_some());
        assert!(norm.button_id("MIC").is_none());
    }

    #[test]
    fn all_three_packs_are_present() {
        let (music, status, solo) = pack_counts();
        assert!(music > 10);
        assert!(status > 10);
        assert!(solo >= 5);
    }

    #[test]
    fn html_escaping_is_safe() {
        assert_eq!(escape_html("<b>\"a&b\"</b>"), "&lt;b&gt;&quot;a&amp;b&quot;&lt;/b&gt;");
    }
}
