# Security Policy

## Supported Versions

Only the latest commit on the `main` branch is actively supported with security updates.

## Reporting a Vulnerability

Please **do not** open public GitHub issues for security vulnerabilities, credential leaks, or exploit reports.

Instead, report privately to the maintainer:
- Telegram: [@heartstealer_x](https://t.me/heartstealer_x)
- Or enable/submit a Private Vulnerability Advisory directly on GitHub Security.

## Secret Hygiene Guidelines

- Never commit `.env` files, `BOT_TOKEN`, `API_HASH`, `MONGO_URI`, or Telegram session strings.
- Only run `/addub <session>` inside a **private DM** with the bot (group usage auto-deletes the message).
- Rotate any credential immediately if accidentally exposed in logs or commits.
