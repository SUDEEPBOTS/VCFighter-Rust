//! Pure-Rust Pyrogram v2 / Kurigram URL-safe Base64 string session decoder.

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use std::fmt;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum SessionError {
    #[error("invalid base64 in string session: {0}")]
    InvalidBase64(#[from] base64::DecodeError),
    #[error("unexpected session length: {0} bytes (expected 271 for v2 or 267 for v1)")]
    InvalidLength(usize),
}

#[derive(Clone)]
pub struct DecodedSession {
    pub dc_id: u8,
    pub api_id: u32,
    pub test_mode: bool,
    pub auth_key: [u8; 256],
    pub user_id: u64,
    pub is_bot: bool,
}

impl fmt::Debug for DecodedSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DecodedSession")
            .field("dc_id", &self.dc_id)
            .field("api_id", &self.api_id)
            .field("test_mode", &self.test_mode)
            .field("auth_key", &"[REDACTED 256B]")
            .field("user_id", &self.user_id)
            .field("is_bot", &self.is_bot)
            .finish()
    }
}

pub fn decode_pyrogram_session(session_str: &str) -> Result<DecodedSession, SessionError> {
    let trimmed = session_str.trim().trim_end_matches('=');
    let raw = URL_SAFE_NO_PAD.decode(trimmed)?;

    if raw.len() == 271 {
        let dc_id = raw[0];
        let api_id = u32::from_be_bytes([raw[1], raw[2], raw[3], raw[4]]);
        let test_mode = raw[5] != 0;
        let mut auth_key = [0u8; 256];
        auth_key.copy_from_slice(&raw[6..262]);
        let user_id = u64::from_be_bytes([
            raw[262], raw[263], raw[264], raw[265], raw[266], raw[267], raw[268], raw[269],
        ]);
        let is_bot = raw[270] != 0;
        return Ok(DecodedSession {
            dc_id,
            api_id,
            test_mode,
            auth_key,
            user_id,
            is_bot,
        });
    }

    if raw.len() == 267 {
        let dc_id = raw[0];
        let api_id = u32::from_be_bytes([raw[1], raw[2], raw[3], raw[4]]);
        let test_mode = raw[5] != 0;
        let mut auth_key = [0u8; 256];
        auth_key.copy_from_slice(&raw[6..262]);
        let user_id = u32::from_be_bytes([raw[262], raw[263], raw[264], raw[265]]) as u64;
        let is_bot = raw[266] != 0;
        return Ok(DecodedSession {
            dc_id,
            api_id,
            test_mode,
            auth_key,
            user_id,
            is_bot,
        });
    }

    Err(SessionError::InvalidLength(raw.len()))
}

/// Encode raw MTProto credentials into a standard Pyrogram v2 URL-safe Base64 string session.
pub fn encode_pyrogram_v2_session(
    dc_id: u8,
    api_id: u32,
    test_mode: bool,
    auth_key: &[u8; 256],
    user_id: u64,
    is_bot: bool,
) -> String {
    let mut raw = Vec::with_capacity(271);
    raw.push(dc_id);
    raw.extend_from_slice(&api_id.to_be_bytes());
    raw.push(u8::from(test_mode));
    raw.extend_from_slice(auth_key);
    raw.extend_from_slice(&user_id.to_be_bytes());
    raw.push(u8::from(is_bot));
    URL_SAFE_NO_PAD.encode(raw)
}

pub fn default_dc_addr(dc_id: u8) -> &'static str {
    match dc_id {
        1 => "149.154.175.53:443",
        2 => "149.154.167.51:443",
        3 => "149.154.175.100:443",
        4 => "149.154.167.91:443",
        5 => "91.108.56.130:443",
        _ => "149.154.167.51:443",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_pyrogram_v2_session() {
        let mut raw = vec![0u8; 271];
        raw[0] = 5;
        raw[1..5].copy_from_slice(&123456_u32.to_be_bytes());
        raw[5] = 0;
        raw[6] = 0xAB;
        raw[262..270].copy_from_slice(&987654321_u64.to_be_bytes());
        raw[270] = 0;
        let encoded = URL_SAFE_NO_PAD.encode(raw);
        let decoded = decode_pyrogram_session(&encoded).unwrap();
        assert_eq!(decoded.dc_id, 5);
        assert_eq!(decoded.api_id, 123456);
        assert_eq!(decoded.user_id, 987654321);
        assert_eq!(decoded.auth_key[0], 0xAB);
        assert!(!decoded.is_bot);
    }

    #[test]
    fn roundtrips_pyrogram_v2_encode_decode() {
        let mut key = [0u8; 256];
        key[0] = 0x11;
        key[255] = 0xEE;
        let encoded = encode_pyrogram_v2_session(5, 38674666, false, &key, 6356015122, false);
        let decoded = decode_pyrogram_session(&encoded).unwrap();
        assert_eq!(decoded.dc_id, 5);
        assert_eq!(decoded.api_id, 38674666);
        assert_eq!(decoded.user_id, 6356015122);
        assert_eq!(decoded.auth_key[0], 0x11);
        assert_eq!(decoded.auth_key[255], 0xEE);
        assert!(!decoded.is_bot);
        assert!(!decoded.test_mode);
    }

    #[test]
    fn rejects_invalid_length() {
        let encoded = URL_SAFE_NO_PAD.encode(vec![1u8; 16]);
        assert!(matches!(
            decode_pyrogram_session(&encoded),
            Err(SessionError::InvalidLength(16))
        ));
    }
}
