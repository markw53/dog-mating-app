# DogMate

A dog-breeding matchmaking app: owners list dogs, find compatible matches,
message each other and leave reviews.

| Folder | What |
|---|---|
| `frontend/` | Next.js web app (`NEXT_PUBLIC_API_URL`, `NEXT_PUBLIC_SOCKET_URL`) |
| `mobile/` | Expo app; API URL set per build in `eas.json` |
| `backend/` | **Original** Node/Express/Prisma API. Still in production until the switch-over; owns the database migrations |
| `backend-rs/` | **New** Rust API (axum, sqlx, socketioxide), a drop-in replacement |
| `contract-tests/` | Black-box API tests and verification scripts that run against either backend |

**Work in progress: Node → Rust backend migration.** Before doing anything
on the backend, read [RUST_MIGRATION.md](RUST_MIGRATION.md) for status,
decisions, open items and gotchas. Deployment runbook:
[backend-rs/DEPLOY.md](backend-rs/DEPLOY.md).

Hosting: Railway (API + Postgres), production domain
`dog-mating-app-production.up.railway.app`.

## Setting up a new machine

Requires Node ≥ 20 and Rust ≥ 1.94 (developed with Node 26 and Rust 1.99.1).
No Postgres or Docker is needed: the tests start a throwaway Postgres
themselves.

```bash
# Node backend: `prisma generate` insists on DATABASE_URL even just to build
cd backend && npm ci && DATABASE_URL=postgresql://x:x@localhost/x npm run build
# Rust backend
cd ../backend-rs && cargo build
# Tests (installs embedded Postgres; its postinstall is allow-listed in package.json)
cd ../contract-tests && npm install
```

## Commands

```bash
cd backend-rs && cargo test && cargo clippy --all-targets && cargo fmt --check
cd contract-tests && npm run test:rust          # API contract suite vs Rust
cd contract-tests && npm run test:node          # same suite vs Node
cd contract-tests && npm run verify:differential  # Node and Rust on one DB give identical JSON
cd contract-tests && npm run verify:migrations    # Rust migrate ⇄ Prisma interchangeable
DATABASE_URL=... JWT_SECRET=... cargo run       # run the Rust API (port 5000)
DATABASE_URL=... cargo run -- migrate           # apply migrations
```

## Conventions

- **The API contract is fixed.** Clients depend on exact response shapes,
  including odd ones. Change behaviour only on purpose, and update
  `contract-tests` in the same change.
- **Keep the Rust code at zero clippy warnings, and `cargo fmt`-clean.**
- **Never commit secrets.** `.env` is git-ignored in both backends.
