# Gatey

Gatey is a self-hosted, single-binary Rust web application for managing a shared residential gate through UniFi Access. It bundles a mobile-first resident PWA and an administrative console directly into one static binary with SQLite.

## Architecture

- **Backend (`server/`):** Rust (`axum`, `tokio`, `rusqlite` bundled WAL SQLite, `reqwest` with `rustls`) — zero Node.js or external database dependencies.
- **Frontend (`web/`):** Vite + React + Tailwind CSS, compiled and embedded into the `gatey` binary via `rust-embed`, with TypeScript DTOs auto-generated from Rust structs via `ts-rs`.
- **Single-process background engine:** Party-mode reconciliation, UniFi access-history sync, UniFi inventory & drift detection, demand-driven warm FFmpeg camera snapshots, and a real-time Server-Sent Events (`/api/events`) hub all run inside the single binary.
- **Unified Bearer API (`api_tokens`):** Supports cookie sessions for browsers and scoped `Authorization: Bearer <token>` access for Apple Shortcuts, Home Assistant, and future native iOS apps.

## Quick start (development)

```bash
cp .env.example .env
npm --prefix web install
npm --prefix web run build
cargo run -- create-admin
cargo run -- serve
```

For hot-reloading frontend development, run `cargo run -- serve` in one terminal and `npm --prefix web run dev` in another (Vite proxies `/api` and `/twilio` to `127.0.0.1:3000`).

## Testing & verification

```bash
mise run check
# or directly:
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
npm --prefix web run build
```

Rust integration tests run against an in-process **Fake UniFi Controller** (`server/tests/fake_unifi.rs`) modeling UniFi's real API quirks (globally unique PINs, visitor deletion retaining PINs, pagination, injected failures).

## Migrating from Gatey v1 (Next.js / Better Auth)

Gatey v2 includes a lossless one-shot importer for existing v1 SQLite databases:

```bash
gatey migrate-v1 /path/to/v1-gatey.sqlite --target /var/lib/gatey/gatey-v2.sqlite
```

- Preserves households, users, gate codes, phone numbers, shortcut tokens, party mode, access history, actor links, service accounts, and audit/Twilio logs.
- Verifies Better Auth's `scrypt` password hashes directly (no forced password resets) and transparently upgrades them to Argon2id on each user's next sign-in.
- Preserves existing iPhone Shortcut token hashes so no one needs to reconfigure their shortcut.
- Strips legacy `@users.gatey.invalid` placeholder emails back to `NULL`.
- Honors existing `/etc/wtr-secrets/gatey.env` variable names (`HOSTNAME`, `PORT`, `BETTER_AUTH_URL`, `UNIFI_*`, `TWILIO_*`, `GATEY_*`).
