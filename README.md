<div align="center">

# VCFighter-Rust

**High-performance Telegram Multi-Client Voice Chat & Real-Time Audio DSP Engine — rewritten in Rust.**

[![CI](https://github.com/SUDEEPBOTS/VCFighter-Rust/actions/workflows/ci.yml/badge.svg)](https://github.com/SUDEEPBOTS/VCFighter-Rust/actions/workflows/ci.yml)
[![Docker Build](https://github.com/SUDEEPBOTS/VCFighter-Rust/actions/workflows/docker.yml/badge.svg)](https://github.com/SUDEEPBOTS/VCFighter-Rust/actions/workflows/docker.yml)
[![Rust](https://img.shields.io/badge/Rust-2021_Edition-000000?style=flat-square&logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![Ferogram](https://img.shields.io/badge/MTProto-Ferogram_0.6-0284c7?style=flat-square)](https://crates.io/crates/ferogram)
[![NTgCalls](https://img.shields.io/badge/WebRTC-NTgCalls_4.0-ea580c?style=flat-square)](https://crates.io/crates/ntgcalls)
[![License: MIT](https://img.shields.io/badge/License-MIT-eab308?style=flat-square)](LICENSE)

> Rewritten from [SUDEEPBOTS/VCFIGHTER](https://github.com/SUDEEPBOTS/VCFIGHTER) (Python / Pyrogram / PyTgCalls) into a single compiled native Rust binary.

</div>

---

## Highlights

- **Single Native Binary:** Shared `tokio` runtime, zero GIL, low RAM overhead across multi-assistant pools.
- **Adaptive 3-Pack Premium Emoji UI:** Verified custom emojis from **Musiciconis**, **StatusPackNew**, and **SoLo_HaMiD**.
  - Telegram **Premium** users automatically see `<tg-emoji>` custom emojis and `icon_custom_emoji_id` buttons.
  - **Standard** users automatically receive crisp Unicode emojis.
  - Toggle anytime with `/emoji auto|premium|standard` with automatic plain-Unicode fallback if rejected by Telegram.
- **Bot API 9.4+ Styled Buttons:** Interactive cards with `primary`, `success`, and `danger` colored inline buttons, small-caps typography, and expandable blockquotes.
- **Real-Time In-Memory Audio DSP:** Pure Rust `PcmDsp` (volume, low-shelf bass EQ, compressor, `-0.5 dB` limiter, echo, pitch shift) + FFmpeg filter bridge with temp-file cleanup.
- **Multi-Client Voice Engine:** `ntgcalls` WebRTC engine with `(chat_id, assistant_index)` stream tracking, no double-joins, `access_hash` persistence, and auto-loop replay via `on_stream_end`.
- **Hot Session Management:** Add or remove Pyrogram v2 assistant sessions at runtime via `/addub` (DM-only, auto-deleted in groups) and `/delub`.
- **Health & Telemetry:** Built-in `axum` `/health` endpoint and `/stats` / `/ping` live dashboard.

---

## Architecture

```mermaid
flowchart LR
    TG["Telegram MTProto (DC1–DC5)"]
    BOT["Bot Dispatcher (ferogram, 4096 queue)"]
    POOL["Multi-Assistant Pool (ferogram, 2048 queue)"]
    RTC["VoiceEngine (ntgcalls / WebRTC)"]
    DSP["Audio DSP (In-Memory PCM + FFmpeg)"]
    UI["Rich UI + Adaptive 3-Pack Emoji"]
    DB["MongoDB + RAM Caches"]

    TG <--> BOT
    TG <--> POOL
    BOT --> UI
    BOT --> DB
    BOT --> POOL
    POOL <--> RTC
    DSP --> RTC
    DB --> DSP
```

---

## Commands

### Voice & Streaming
| Command | Access | Description |
| :--- | :---: | :--- |
| `/join [chat_id]` | Sudo / Owner | Connect configured assistants to a voice chat |
| `/leave [chat_id]` | Sudo / Owner | Disconnect assistants from an active voice chat |
| `/stop` | Sudo / Owner | Stop all active streams and clean up temp files |
| `/loop <on\|off>` | Sudo / Owner | Toggle continuous stream replay |
| `/dm` / `/auto` | Sudo / Owner | Switch between DM voice-note and Auto mode |

### Audio DSP & Presets
| Command | Access | Description |
| :--- | :---: | :--- |
| `/dsp` | Sudo / Owner | Open interactive DSP Studio panel |
| `/preset <clean\|bass\|max\|deep\|high>` | Sudo / Owner | Apply a preset DSP profile immediately |
| `/vol <0.1-50>` | Sudo / Owner | Set output gain multiplier |
| `/bass <0-40>` | Sudo / Owner | Set low-shelf bass boost (`dB`) |
| `/pitch <normal\|demon\|chipmunk>` | Sudo / Owner | Set pitch shift profile |

### UI, Telemetry & Admin
| Command | Access | Description |
| :--- | :---: | :--- |
| `/start` | All | Rich start card with live engine status |
| `/help` | All | Expandable command reference |
| `/config` / `/settings` | Sudo / Owner | Full interactive Control Center |
| `/emoji <auto\|premium\|standard>` | Sudo / Owner | Adaptive Premium emoji rendering mode |
| `/ping` / `/stats` | All | Bot RTT, DB ping, RAM, uptime, emoji pack counts |
| `/id` | All | Show User ID, Chat ID & detected Premium badge |
| `/targets` | Sudo / Owner | List saved target voice chats |
| `/userbots` | Owner | Inspect connected assistant pool and DC RTT |
| `/addub <session>` | Owner (DM) | Hot-add a Pyrogram v2 assistant session |
| `/delub <index>` | Owner | Disconnect and remove an assistant session |
| `/addsudo` / `/delsudo` / `/sudolist` | Owner | Manage sudo authorization |

---

## Quick Start

### 1. Configure `.env`
```bash
cp .env.example .env
# Fill in API_ID, API_HASH, BOT_TOKEN, MONGO_URI, OWNER_ID
```

### 2. Run with Docker
```bash
docker build -t vcfighter-rust .
docker run --env-file .env -p 8080:8080 vcfighter-rust
```

### 3. Run Locally with Cargo
```bash
cargo test --no-default-features
cargo run --release
```

Health check: `GET http://localhost:8080/health`

---

## Roadmap

- [x] Repository setup, metadata, governance docs, and MIT license
- [x] Cargo project scaffold + `Dockerfile` + `railway.toml` + GitHub Actions CI & Docker CI
- [x] MongoDB persistence layer with hydrated in-memory caches
- [x] Native `ferogram` bot dispatcher & multi-assistant pool (DC5 fast-flow, hot `/addub` & `/delub`)
- [x] `ntgcalls` WebRTC voice engine with multi-client tracking and auto-loop replay
- [x] In-memory PCM Audio DSP + FFmpeg filter bridge + presets (`/preset`, `/vol`, `/bass`, `/pitch`)
- [x] Adaptive 3-pack Premium emoji UI (`Musiciconis`, `StatusPackNew`, `SoLo_HaMiD`) + Bot API 9.4+ colored buttons
- [ ] Live `/auto` audio capture loopback via `ntgcalls` frame callback
- [ ] Bot MTProto session persistence in MongoDB
- [ ] Benchmark report vs legacy Python implementation

---

## Contributing & Security

- Please read [CONTRIBUTING.md](CONTRIBUTING.md) and [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md) before opening a PR.
- Report security issues privately as described in [SECURITY.md](SECURITY.md).
- See [CHANGELOG.md](CHANGELOG.md) for release notes.

## License

Licensed under the [MIT License](LICENSE). Copyright (c) 2026 **SUDEEPBOTS**.
