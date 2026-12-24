//! Lightweight Telegram Bot API 9.4+ client for sending & editing rich HTML cards
//! with adaptive custom emojis (`<tg-emoji>` + `icon_custom_emoji_id`) and automatic
//! plain-Unicode fallback whenever Telegram rejects custom emoji entities.

use crate::ui::emoji::EmojiCtx;
use crate::ui::rich::{Keyboard, RichCard};
use anyhow::{anyhow, Result};
use reqwest::Client;
use serde_json::{json, Value};
use std::path::Path;
use std::time::Duration;
use tracing::{debug, warn};

#[derive(Clone)]
pub struct BotApi {
    http: Client,
    base_url: String,
    token: String,
}

impl BotApi {
    pub fn new(token: &str) -> Self {
        let http = Client::builder()
            .tcp_nodelay(true)
            .timeout(Duration::from_secs(20))
            .build()
            .expect("bot api http client");
        Self {
            http,
            base_url: format!("https://api.telegram.org/bot{token}"),
            token: token.to_string(),
        }
    }

    async fn call(&self, method: &str, payload: Value) -> Result<Value> {
        let url = format!("{}/{method}", self.base_url);
        let resp = self.http.post(url).json(&payload).send().await?;
        let status = resp.status();
        let body: Value = resp.json().await?;
        if body.get("ok").and_then(Value::as_bool) == Some(true) {
            return Ok(body);
        }
        let desc = body
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or("unknown Telegram error");
        Err(anyhow!("BotAPI {method} ({status}): {desc}"))
    }

    pub async fn send_card(
        &self,
        chat_id: i64,
        reply_to: Option<i32>,
        card: &RichCard,
    ) -> Result<()> {
        let markup = build_markup(&card.buttons, card.premium_used);
        let mut payload = json!({
            "chat_id": chat_id,
            "text": card.html,
            "parse_mode": "HTML",
            "disable_web_page_preview": true,
            "reply_markup": markup,
        });
        if let Some(mid) = reply_to {
            payload["reply_to_message_id"] = json!(mid);
        }

        match self.call("sendMessage", payload).await {
            Ok(_) => Ok(()),
            Err(e) if card.premium_used && is_emoji_error(&e.to_string()) => {
                debug!("Retrying sendMessage without custom emoji entities: {e}");
                let plain_markup = build_markup(&card.buttons, false);
                let mut retry = json!({
                    "chat_id": chat_id,
                    "text": card.stripped_fallback(),
                    "parse_mode": "HTML",
                    "disable_web_page_preview": true,
                    "reply_markup": plain_markup,
                });
                if let Some(mid) = reply_to {
                    retry["reply_to_message_id"] = json!(mid);
                }
                self.call("sendMessage", retry).await.map(|_| ())
            }
            Err(e) => Err(e),
        }
    }

    pub async fn edit_card(
        &self,
        chat_id: i64,
        message_id: i32,
        card: &RichCard,
    ) -> Result<()> {
        let payload = json!({
            "chat_id": chat_id,
            "message_id": message_id,
            "text": card.html,
            "parse_mode": "HTML",
            "disable_web_page_preview": true,
            "reply_markup": build_markup(&card.buttons, card.premium_used),
        });
        match self.call("editMessageText", payload).await {
            Ok(_) => Ok(()),
            Err(e) if e.to_string().contains("message is not modified") => Ok(()),
            Err(e) if card.premium_used && is_emoji_error(&e.to_string()) => {
                let retry = json!({
                    "chat_id": chat_id,
                    "message_id": message_id,
                    "text": card.stripped_fallback(),
                    "parse_mode": "HTML",
                    "disable_web_page_preview": true,
                    "reply_markup": build_markup(&card.buttons, false),
                });
                match self.call("editMessageText", retry).await {
                    Ok(_) => Ok(()),
                    Err(e2) if e2.to_string().contains("message is not modified") => Ok(()),
                    Err(e2) => Err(e2),
                }
            }
            Err(e) => Err(e),
        }
    }

    pub async fn send_text(
        &self,
        chat_id: i64,
        reply_to: Option<i32>,
        html: &str,
        ctx: EmojiCtx,
    ) {
        let card = RichCard {
            html: html.to_string(),
            buttons: vec![],
            premium_used: ctx.premium,
        };
        if let Err(e) = self.send_card(chat_id, reply_to, &card).await {
            warn!("send_text failed in {chat_id}: {e}");
        }
    }

    pub async fn delete_message(&self, chat_id: i64, message_id: i32) {
        let _ = self
            .call(
                "deleteMessage",
                json!({ "chat_id": chat_id, "message_id": message_id }),
            )
            .await;
    }

    pub async fn answer_callback(&self, query_id: i64, text: Option<&str>, alert: bool) {
        let mut payload = json!({
            "callback_query_id": query_id.to_string(),
            "show_alert": alert,
        });
        if let Some(t) = text {
            payload["text"] = json!(t);
        }
        let _ = self.call("answerCallbackQuery", payload).await;
    }

    /// Download a Telegram file by `file_id` (helper for Bot API media fallback).
    #[allow(dead_code)]
    pub async fn download_file(&self, file_id: &str, dest: &Path) -> Result<()> {
        let info = self.call("getFile", json!({ "file_id": file_id })).await?;
        let file_path = info
            .pointer("/result/file_path")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("getFile missing file_path"))?;
        let url = format!("https://api.telegram.org/file/bot{}/{file_path}", self.token);
        let bytes = self.http.get(url).send().await?.bytes().await?;
        if let Some(parent) = dest.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        tokio::fs::write(dest, bytes).await?;
        Ok(())
    }
}

fn build_markup(rows: &Keyboard, include_custom_emoji: bool) -> Value {
    let inline_keyboard: Vec<Vec<Value>> = rows
        .iter()
        .map(|row| {
            row.iter()
                .map(|btn| {
                    let mut obj = json!({ "text": btn.text });
                    if let Some(cb) = &btn.callback_data {
                        obj["callback_data"] = json!(cb);
                    }
                    if let Some(u) = &btn.url {
                        obj["url"] = json!(u);
                    }
                    if include_custom_emoji {
                        if let Some(eid) = &btn.icon_custom_emoji_id {
                            obj["icon_custom_emoji_id"] = json!(eid);
                        }
                    }
                    if let Some(style) = &btn.style {
                        obj["style"] = json!(style);
                    }
                    obj
                })
                .collect()
        })
        .collect();
    json!({ "inline_keyboard": inline_keyboard })
}

fn is_emoji_error(msg: &str) -> bool {
    let low = msg.to_ascii_lowercase();
    low.contains("emoji") || low.contains("premium") || low.contains("entity")
}
