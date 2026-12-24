//! Client for `https://tgtools.dpdns.org/api/v2` string session generator.
//!
//! Used by the interactive "Add by Number" DM wizard to generate a Pyrogram v2
//! string session from a phone number + OTP (+ optional 2FA password), then
//! immediately connect the assistant without leaving the bot.

use anyhow::{anyhow, Result};
use reqwest::Client;
use serde_json::{json, Value};
use std::time::Duration;

const DEFAULT_BASE: &str = "https://tgtools.dpdns.org/api/v2";

#[derive(Debug, Clone)]
pub enum VerifyOutcome {
    TwoFactorRequired { session_token: String },
    Completed {
        pyrogram_v2_session: String,
        user_id: i64,
        name: String,
    },
}

#[derive(Clone)]
pub struct TgToolsClient {
    http: Client,
    base: String,
}

impl TgToolsClient {
    pub fn new(base_override: Option<String>) -> Self {
        let http = Client::builder()
            .tcp_nodelay(true)
            .timeout(Duration::from_secs(30))
            .build()
            .expect("tgtools http client");
        let base = base_override
            .unwrap_or_else(|| DEFAULT_BASE.to_string())
            .trim_end_matches('/')
            .to_string();
        Self { http, base }
    }

    pub async fn send_code(&self, phone_number: &str) -> Result<String> {
        let payload = json!({
            "phone_number": phone_number.trim(),
            "api_mode": "auto",
            "session_type": "pyrogram_v2",
            "send_to_me": false,
        });
        let data = self.post("/send-code", payload).await?;
        data.pointer("/data/session_token")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| anyhow!("tgtools missing session_token"))
    }

    pub async fn verify_code(&self, session_token: &str, raw_code: &str) -> Result<VerifyOutcome> {
        let clean: String = raw_code.chars().filter(|c| c.is_ascii_digit()).collect();
        if clean.is_empty() {
            return Err(anyhow!("OTP code must contain digits"));
        }
        let payload = json!({
            "session_token": session_token,
            "phone_code": clean,
            "code": clean,
        });
        let data = self.post("/verify-code", payload).await?;
        parse_verify_outcome(&data)
    }

    pub async fn verify_2fa(&self, session_token: &str, password: &str) -> Result<VerifyOutcome> {
        let payload = json!({
            "session_token": session_token,
            "password": password,
        });
        let data = self.post("/verify-2fa", payload).await?;
        parse_verify_outcome(&data)
    }

    pub async fn cancel(&self, session_token: &str) {
        let _ = self
            .post("/cancel", json!({ "session_token": session_token }))
            .await;
    }

    async fn post(&self, path: &str, payload: Value) -> Result<Value> {
        let url = format!("{}{path}", self.base);
        let resp = self
            .http
            .post(url)
            .json(&payload)
            .send()
            .await
            .map_err(|e| anyhow!("tgtools request failed: {e}"))?;
        let status = resp.status();
        let body: Value = resp
            .json()
            .await
            .map_err(|e| anyhow!("tgtools invalid JSON ({status}): {e}"))?;
        if status.is_success() && body.get("success").and_then(Value::as_bool) == Some(true) {
            return Ok(body);
        }
        let msg = body
            .get("message")
            .or_else(|| body.get("error"))
            .and_then(Value::as_str)
            .unwrap_or("tgtools API error");
        Err(anyhow!("{msg}"))
    }
}

fn parse_verify_outcome(data: &Value) -> Result<VerifyOutcome> {
    if data.get("status").and_then(Value::as_str) == Some("2FA_REQUIRED") {
        let tok = data
            .pointer("/data/session_token")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("2FA required but missing session_token"))?;
        return Ok(VerifyOutcome::TwoFactorRequired {
            session_token: tok.to_string(),
        });
    }

    let inner = data
        .get("data")
        .ok_or_else(|| anyhow!("tgtools response missing data object"))?;

    let session = extract_pyrogram_v2_session(inner)
        .ok_or_else(|| anyhow!("tgtools response missing pyrogram_v2 string session"))?;
    let user_id = inner
        .pointer("/user/id")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let first = inner
        .pointer("/user/first_name")
        .and_then(Value::as_str)
        .unwrap_or("Assistant");
    let last = inner
        .pointer("/user/last_name")
        .and_then(Value::as_str)
        .unwrap_or("");
    let name = format!("{first} {last}").trim().to_string();

    Ok(VerifyOutcome::Completed {
        pyrogram_v2_session: session,
        user_id,
        name,
    })
}

fn extract_pyrogram_v2_session(inner: &Value) -> Option<String> {
    for ptr in [
        "/all_sessions/pyrogram_v2",
        "/all_sessions/pyrogram",
        "/session_string",
        "/session",
    ] {
        if let Some(s) = inner.pointer(ptr).and_then(Value::as_str) {
            let t = s.trim();
            if !t.is_empty() {
                return Some(t.to_string());
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_2fa_required_outcome() {
        let v = json!({
            "success": true,
            "status": "2FA_REQUIRED",
            "data": { "session_token": "tok123" }
        });
        match parse_verify_outcome(&v).unwrap() {
            VerifyOutcome::TwoFactorRequired { session_token } => {
                assert_eq!(session_token, "tok123");
            }
            _ => panic!("expected 2FA"),
        }
    }

    #[test]
    fn extracts_pyrogram_v2_session_from_all_sessions() {
        let v = json!({
            "success": true,
            "data": {
                "all_sessions": { "pyrogram_v2": "SAMPLE_SESSION_V2" },
                "user": { "id": 42, "first_name": "Bot", "last_name": "Helper" }
            }
        });
        match parse_verify_outcome(&v).unwrap() {
            VerifyOutcome::Completed {
                pyrogram_v2_session,
                user_id,
                name,
            } => {
                assert_eq!(pyrogram_v2_session, "SAMPLE_SESSION_V2");
                assert_eq!(user_id, 42);
                assert_eq!(name, "Bot Helper");
            }
            _ => panic!("expected completed"),
        }
    }
}
