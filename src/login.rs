//! Built-in native MTProto user authentication using `ferogram` directly.
//!
//! Replaces external third-party session generator APIs:
//! - Connects straight to Telegram MTProto DCs from this server.
//! - Handles `request_login_code` -> `sign_in` -> optional 2FA `check_password`.
//! - Exports a real Pyrogram v2 Base64 string session from the saved `auth_key`.

use crate::session::encode_pyrogram_v2_session;
use anyhow::{anyhow, Result};
use ferogram::{InMemoryBackend, SessionBackend, ShutdownToken, SignInError};
use std::sync::Arc;
use std::time::Duration;
use tracing::{info, warn};

pub enum LoginState {
    AwaitOtp {
        client: ferogram::Client,
        shutdown: ShutdownToken,
        backend: Arc<InMemoryBackend>,
        login_token: ferogram::LoginToken,
        api_id: u32,
        phone: String,
    },
    Await2fa {
        client: ferogram::Client,
        shutdown: ShutdownToken,
        backend: Arc<InMemoryBackend>,
        pw_token: ferogram::PasswordToken,
        api_id: u32,
    },
}

impl LoginState {
    pub fn cancel(self) {
        match self {
            Self::AwaitOtp { shutdown, .. } | Self::Await2fa { shutdown, .. } => {
                shutdown.cancel();
            }
        }
    }
}

pub enum StepResult {
    /// Account requires 2FA cloud password; state transitioned cleanly.
    Need2fa { next: LoginState },
    /// Sign-in completed and a Pyrogram v2 string session was exported.
    Done {
        pyrogram_v2_session: String,
        user_id: i64,
        dc_id: u8,
    },
}

/// Start a fresh temporary MTProto client and request an OTP code directly from Telegram.
pub async fn start_phone_login(api_id: i32, api_hash: &str, phone: &str) -> Result<LoginState> {
    let clean_phone = phone.trim().replace([' ', '-'], "");
    let backend = Arc::new(InMemoryBackend::new());
    let (client, shutdown) = tokio::time::timeout(
        Duration::from_secs(20),
        ferogram::Client::builder()
            .api_id(api_id)
            .api_hash(api_hash)
            .session_backend(Arc::clone(&backend) as Arc<dyn SessionBackend>)
            .update_queue_capacity(64)
            .connect(),
    )
    .await
    .map_err(|_| anyhow!("MTProto connect timeout"))?
    .map_err(|e| anyhow!("MTProto connect failed: {e}"))?;

    let outcome = tokio::time::timeout(
        Duration::from_secs(20),
        client.request_login_code(&clean_phone),
    )
    .await
    .map_err(|_| {
        shutdown.cancel();
        anyhow!("request_login_code timeout")
    })?
    .map_err(|e| {
        shutdown.cancel();
        anyhow!("{e}")
    })?;

    let login_token = match outcome {
        ferogram::SendCodeOutcome::CodeRequired(tok) => tok,
        ferogram::SendCodeOutcome::AlreadyAuthorized(name) => {
            shutdown.cancel();
            return Err(anyhow!("Already authorized as {name}"));
        }
    };

    info!("Native MTProto OTP dispatched for masked phone (len={})", clean_phone.len());
    Ok(LoginState::AwaitOtp {
        client,
        shutdown,
        backend,
        login_token,
        api_id: api_id.max(0) as u32,
        phone: clean_phone,
    })
}

/// Submit the OTP code for an active `AwaitOtp` login state.
/// On `SignInError::PasswordRequired`, returns `StepResult::Need2fa` with the `Await2fa` state.
/// On invalid/wrong code, returns `Err` (caller should restart or prompt retry).
pub async fn submit_otp(state: LoginState, raw_code: &str) -> Result<(Option<LoginState>, StepResult)> {
    let LoginState::AwaitOtp {
        client,
        shutdown,
        backend,
        login_token,
        api_id,
        phone,
    } = state
    else {
        return Err(anyhow!("Not waiting for OTP code"));
    };

    let code: String = raw_code.chars().filter(|c| c.is_ascii_digit()).collect();
    if code.is_empty() {
        return Ok((
            Some(LoginState::AwaitOtp {
                client,
                shutdown,
                backend,
                login_token,
                api_id,
                phone,
            }),
            StepResult::Done {
                pyrogram_v2_session: String::new(),
                user_id: 0,
                dc_id: 0,
            },
        ));
    }

    match tokio::time::timeout(Duration::from_secs(20), client.sign_in(&login_token, &code)).await {
        Ok(Ok(_name)) => {
            let (session, user_id, dc_id) = export_pyrogram_v2(&client, &backend, api_id).await?;
            shutdown.cancel();
            Ok((
                None,
                StepResult::Done {
                    pyrogram_v2_session: session,
                    user_id,
                    dc_id,
                },
            ))
        }
        Ok(Err(SignInError::PasswordRequired(pw_token))) => {
            info!("Account requires 2FA cloud password");
            Ok((
                None,
                StepResult::Need2fa {
                    next: LoginState::Await2fa {
                        client,
                        shutdown,
                        backend,
                        pw_token: *pw_token,
                        api_id,
                    },
                },
            ))
        }
        Ok(Err(e)) => {
            let msg = format!("{e}");
            warn!("Native MTProto sign_in failed: {msg}");
            shutdown.cancel();
            Err(anyhow!("{msg}"))
        }
        Err(_) => {
            shutdown.cancel();
            Err(anyhow!("sign_in timed out"))
        }
    }
}

/// Submit the Telegram 2FA cloud password for an active `Await2fa` login state.
pub async fn submit_2fa(state: LoginState, password: &str) -> Result<StepResult> {
    let LoginState::Await2fa {
        client,
        shutdown,
        backend,
        pw_token,
        api_id,
    } = state
    else {
        return Err(anyhow!("Not waiting for 2FA password"));
    };

    match tokio::time::timeout(
        Duration::from_secs(20),
        client.check_password(pw_token, password),
    )
    .await
    {
        Ok(Ok(_)) => {
            let (session, user_id, dc_id) = export_pyrogram_v2(&client, &backend, api_id).await?;
            shutdown.cancel();
            Ok(StepResult::Done {
                pyrogram_v2_session: session,
                user_id,
                dc_id,
            })
        }
        Ok(Err(e)) => {
            let msg = format!("{e}");
            warn!("Native MTProto check_password failed: {msg}");
            shutdown.cancel();
            Err(anyhow!("{msg}"))
        }
        Err(_) => {
            shutdown.cancel();
            Err(anyhow!("2FA verification timed out"))
        }
    }
}

async fn export_pyrogram_v2(
    client: &ferogram::Client,
    backend: &Arc<InMemoryBackend>,
    api_id: u32,
) -> Result<(String, i64, u8)> {
    client
        .save_session()
        .await
        .map_err(|e| anyhow!("save_session failed: {e}"))?;
    let persisted = backend
        .load()
        .map_err(|e| anyhow!("session backend load failed: {e}"))?
        .ok_or_else(|| anyhow!("no persisted session after login"))?;

    let dc_id = persisted.home_dc_id;
    let dc_entry = persisted
        .dcs
        .iter()
        .find(|d| d.dc_id == dc_id && d.auth_key.is_some())
        .or_else(|| persisted.dcs.iter().find(|d| d.auth_key.is_some()))
        .ok_or_else(|| anyhow!("missing auth_key for DC {dc_id}"))?;
    let auth_key = dc_entry
        .auth_key
        .ok_or_else(|| anyhow!("empty auth_key for DC {dc_id}"))?;

    let me = client
        .get_me()
        .await
        .map_err(|e| anyhow!("get_me after login failed: {e}"))?;

    let sess = encode_pyrogram_v2_session(
        dc_entry.dc_id as u8,
        api_id,
        false,
        &auth_key,
        me.id.max(0) as u64,
        false,
    );
    Ok((sess, me.id, dc_entry.dc_id as u8))
}
