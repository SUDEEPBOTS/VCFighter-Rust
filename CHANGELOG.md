# Changelog

All notable changes to **VCFighter-Rust** are documented in this file.

## [0.2.0] - 2026-12-24

### Added
- **Colored Bot API 9.4+ Inline Button Styles** (`primary`, `success`, `danger`) across all rich interactive panels.
- **New Commands:** `/dsp`, `/vol`, `/bass`, `/pitch`, `/preset`, `/loop`, `/stats`, `/targets`, `/id`, `/addub`, `/delub`.
- **DSP Presets:** `clean`, `bass`, `max`, `deep`, `high` via `/preset` and inline DSP Studio buttons.
- **Repository Governance & CI:** Issue templates (YAML forms), PR template, Dependabot (`cargo` + `github-actions`), Docker Build workflow, `SECURITY.md`, `CONTRIBUTING.md`, `CODE_OF_CONDUCT.md`, and `CHANGELOG.md`.

### Fixed
- Tracked active voice streams per `(chat_id, assistant_index)` so multi-assistant `/stop` and `/leave` clean up every session cleanly.
- Prevented double-joining already connected WebRTC calls in `VoiceEngine::play_file`.
- Wired `ntgcalls::on_stream_end` broadcast events for real auto-loop replay.
- Cleaned up generated `*_filtered.ogg` temp files when stopping streams.
- Added a 10-minute TTL on the in-memory user Premium metadata cache.
- Auto-deleted accidental `/addub` commands sent in group chats.

## [0.1.0] - 2026-12-24

### Added
- Initial Rust rewrite scaffold using `ferogram`, `ntgcalls`, `tokio`, `mongodb`, and `axum`.
- Adaptive 3-pack Telegram Premium emoji engine (`Musiciconis`, `StatusPackNew`, `SoLo_HaMiD`) with automatic Unicode fallback.
- In-memory PCM Audio DSP processor (`PcmDsp`) + FFmpeg filter bridge + unit tests.
- Multi-assistant pool with DC5 fast-flow selection and Pyrogram v2 session decoder.
- Interactive rich HTML cards (`/start`, `/help`, `/config`, DSP Studio, Audio Engine, `/ping`, `/userbots`).
