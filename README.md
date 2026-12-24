<div align="center">

# VCFighter-Rust

**High-performance Telegram Multi-Client Voice Chat & Real-Time Audio DSP Engine — rewritten in Rust.**

[![Rust](https://img.shields.io/badge/Rust-2021_Edition-000000?style=for-the-badge&logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![Tokio](https://img.shields.io/badge/Runtime-Tokio_Async-1f2937?style=for-the-badge)](https://tokio.rs/)
[![Ferogram](https://img.shields.io/badge/MTProto-Ferogram-0284c7?style=for-the-badge)](https://crates.io/crates/ferogram)
[![NTgCalls](https://img.shields.io/badge/WebRTC-NTgCalls-ea580c?style=for-the-badge)](https://crates.io/crates/ntgcalls)
[![MongoDB](https://img.shields.io/badge/Database-MongoDB-16a34a?style=for-the-badge&logo=mongodb&logoColor=white)](https://www.mongodb.com/)
[![License: MIT](https://img.shields.io/badge/License-MIT-eab308?style=for-the-badge)](LICENSE)

> **Status:** Active rewrite from [SUDEEPBOTS/VCFIGHTER](https://github.com/SUDEEPBOTS/VCFIGHTER) (Python / Pyrogram / PyTgCalls) to native Rust.

</div>

---

## Overview

**VCFighter-Rust** is a lightweight, low-latency, multi-client Telegram Voice Chat engine built with native Rust MTProto (`ferogram`), WebRTC media streaming (`ntgcalls`), async concurrency (`tokio`), and real-time in-memory audio DSP.

The original Python implementation writes filtered audio to disk (`*_filtered.ogg`) via FFmpeg subprocesses and carries Pyrogram + Python runtime overhead per client. This rewrite replaces that architecture with a single compiled binary, shared Tokio runtime, cached MTProto/group-call state, and streaming DSP processing.

---

## Why Rust vs Python?

| Area | Legacy Python ([VCFIGHTER](https://github.com/SUDEEPBOTS/VCFIGHTER)) | VCFighter-Rust |
| :--- | :--- | :--- |
| **Runtime & Memory** | Python + Pyrogram + PyTgCalls per client | Single native binary on shared Tokio runtime |
| **Concurrency** | GIL + Python event loop | Lock-free async tasks (`DashMap`, `tokio`) |
| **Voice Signaling** | PyTgCalls wrapper | Direct `ferogram` MTProto + `ntgcalls` WebRTC |
| **Audio DSP Pipeline** | Disk temp file (`ffmpeg ... out_filtered.ogg`) + wait | In-memory PCM streaming / native DSP filters |
| **DC Routing & Latency** | Standard reconnect | Fastest DC flow selection + cached `access_hash` |
| **Deployment** | Python venv + native wheels | Static/slim container binary |

*(Note: Telegram server-side call limits such as `JoinGroupCall` RPC processing, DTLS handshake, and flood-waits are platform bounds and remain constant across languages.)*

---

## Architecture

```mermaid
flowchart LR
    TG["Telegram MTProto (DC1–DC5)"]
    BOT["Bot Dispatcher (ferogram)"]
    POOL["Multi-Assistant Pool (ferogram)"]
    RTC["DirectVcEngine (ntgcalls / WebRTC)"]
    DSP["Audio DSP Pipeline (In-Memory PCM / FFmpeg)"]
    DB["MongoDB (Settings, Sudo, Sessions, Cache)"]

    TG <--> BOT
    TG <--> POOL
    BOT --> DB
    BOT --> POOL
    POOL <--> RTC
    DSP --> RTC
    DB --> DSP
```

### Core Goals
- **Fast Multi-Client Pool:** Manage multiple authorized assistant sessions over native `ferogram` with fast DC endpoint selection and generous update queues to absorb bursts.
- **Zero-Wait Prejoin:** Optimistic `phone.JoinGroupCall` + `access_hash` persistence in MongoDB for instant voice-chat joins.
- **Real-Time Audio DSP:** Low-latency gain, bass boost, pitch shift, compressor, limiter, and echo controls — eliminating unnecessary disk round-trips.
- **Persistent Control Plane:** MongoDB-backed settings, sudo authorization, and inline interactive configuration panels.
- **Clean Observability:** Structured `tracing` logs, latency breakdowns, and built-in `/health` endpoint.

---

## Planned Audio DSP Controls

| Filter | Description |
| :--- | :--- |
| **Volume / Gain** | Adjustable output gain multiplier |
| **Bass EQ** | Low-frequency shelf / boost (`dB`) |
| **Compressor** | Dynamic range compression |
| **Limiter** | Peak ceiling protection (`-0.5 dB`) |
| **Pitch Profiles** | `normal`, low-pitch, and high-pitch resampling |
| **Echo / Reverb** | Configurable delay & decay |

---

## Planned Commands

| Command | Scope | Description |
| :--- | :--- | :--- |
| `/start` | All | Bot status and quick overview |
| `/help` | All | Command reference |
| `/join <chat_id>` | Sudo / Owner | Connect configured assistants to a voice chat |
| `/leave <chat_id>` | Sudo / Owner | Disconnect assistants from an active voice chat |
| `/stop` | Sudo / Owner | Stop active stream and clear temporary state |
| `/config` | Sudo / Owner | Interactive inline DSP & stream settings panel |
| `/dm` | Sudo / Owner | Toggle DM voice-note forwarding mode |
| `/auto` | Sudo / Owner | Toggle live voice-capture / loopback mode *(pending `ntgcalls` capture verification)* |
| `/userbots` | Owner | Inspect connected assistant status and DC RTT |
| `/sudo` | Owner | Manage authorized sudo users |

---

## Environment Variables

Store all secrets strictly in `.env` (never commit real credentials or string sessions to git).

| Variable | Required | Description |
| :--- | :---: | :--- |
| `API_ID` | **Yes** | Telegram API ID from [my.telegram.org](https://my.telegram.org) |
| `API_HASH` | **Yes** | Telegram API Hash from [my.telegram.org](https://my.telegram.org) |
| `BOT_TOKEN` | **Yes** | Bot token from [@BotFather](https://t.me/BotFather) |
| `MONGO_URI` | **Yes** | MongoDB connection string |
| `OWNER_ID` | **Yes** | Primary owner Telegram user ID |
| `STARTUP_SESSIONS` | Optional | Comma-separated assistant session strings |
| `SUDO_USERS` | Optional | Comma-separated authorized sudo user IDs |
| `LOG_CHANNEL` | Optional | Log group/channel ID (`-100...`) |
| `DEFAULT_MODE` | Optional | Default trigger mode (`dm` or `auto`) |
| `PORT` | Optional | HTTP health server port (default: `8080`) |

---

## Roadmap

- [x] Initialize repository, metadata, and architecture specification
- [ ] Verify `ntgcalls` Rust bindings for live audio capture / loopback support
- [ ] Scaffold Cargo workspace (`config`, `db`, `bot`, `userbot`, `voice`, `dsp`, `web`)
- [ ] Port MongoDB store (settings, sudo list, assistant sessions, cached `access_hash`)
- [ ] Port `ferogram` bot dispatcher + multi-assistant pool with DC5 fast-flow
- [ ] Integrate `ntgcalls` WebRTC engine + streaming audio DSP pipeline
- [ ] Port interactive inline `/config` & `/settings` control panels
- [ ] Add `Dockerfile`, CI workflow, and benchmark comparison vs Python version

---

## Related Projects

- **[SUDEEPBOTS/VCFIGHTER](https://github.com/SUDEEPBOTS/VCFIGHTER)** — Original Python implementation (Pyrogram v2 + PyTgCalls)

## Security & Responsible Use

- Never commit `.env` files, bot tokens, MongoDB URIs, or Telegram session strings.
- Use this engine responsibly and in compliance with Telegram's Terms of Service and group administrator permissions.
- To report security issues, please open a private report or contact the maintainer directly.

## License

Licensed under the [MIT License](LICENSE). Copyright (c) 2026 **SUDEEPBOTS**.
