# Contributing to VCFighter-Rust

Contributions, bug fixes, DSP improvements, and documentation updates are welcome!

## Development Workflow

1. Fork the repository and create a feature branch:
   ```bash
   git checkout -b feat/my-improvement
   ```
2. Keep changes focused and modular (`config`, `dsp`, `db`, `ui`, `userbot`, `voice`, `handlers`).
3. Add unit tests for pure logic (DSP filters, config presets, emoji rendering, parsers).
4. Verify locally before opening a PR:
   ```bash
   cargo check --no-default-features
   cargo test --no-default-features
   cargo check --features voice-native
   ```
5. Make sure no `.env` secrets, tokens, or session strings are included.
6. Open a Pull Request describing the change and test results.

## Code Style

- Follow standard `rustfmt` formatting.
- Keep user-facing UI compatible with both Premium and non-Premium Telegram accounts via `EmojiCtx`.
- Prefer clear, minimal error handling with `anyhow` and `tracing`.
