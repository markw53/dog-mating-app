# Rust backend migration — status and handoff

The backend is being moved from Node/Express/Prisma (`backend/`) to Rust
(`backend-rs/`), with the API kept **exactly** the same so the web and mobile
apps need no changes.

_Last updated: 2026-12-24._

## Where things stand

| Stage | Status |
|---|---|
| 1. Contract tests for the current API (`contract-tests/`) | ✅ Done — 228 tests; pass against both servers |
| 2. Rust port (`backend-rs/`) | ✅ Done — every route, Socket.io, push, email, uploads, geocoding |
| 3. Deployment setup (Dockerfile, `railway.json`, `dogmate-api migrate`) | ✅ Done and verified locally (no Docker on the dev machine; the Dockerfile's steps were reproduced natively) |
| 4. Staging deploy on Railway + manual integration checklist | ⏳ **Not confirmed.** Ask the user whether they've done this. Steps: `backend-rs/DEPLOY.md` §1 |
| 5. Production switch-over | ⏳ Not started (`backend-rs/DEPLOY.md` §2) |
| 6. Retire the Node backend | ⏳ After production has run cleanly for a while (`backend-rs/DEPLOY.md` §3) |

Everything above is committed and pushed to `origin/master`.

## How it was verified

Run these after any backend change (setup: see `CLAUDE.md`):

```bash
cd backend-rs && cargo test && cargo clippy --all-targets   # 25 unit tests, 0 warnings
cd ../contract-tests
npm run test:rust            # 228 API contract tests against Rust
npm run test:node            # the same suite against Node (until it's deleted)
npm run verify:differential  # both servers on ONE database: identical JSON from 20 read endpoints,
                             # passwords and tokens work across both
npm run verify:migrations    # Rust migrate ⇄ prisma migrate deploy interchangeable;
                             # a broken migration rolls back and is retried
```

What the tests **can't** cover (needs real credentials, checked by hand on
staging using the checklist in `DEPLOY.md`): Cloudinary uploads, SMTP email,
Discord webhook, Web Push and Expo push delivery, geocoding via
postcodes.io/Nominatim.

## Decisions, and why

- **Byte-for-byte API compatibility, quirks included.** Kept on purpose so
  clients don't change. The contract tests pin them. Notable quirks:
  - Some errors are `{ success:false, message }` and others a bare `{ message }`.
  - Approving or rejecting an unknown dog id returns **500**, not 404.
  - Emails go through validator.js `normalizeEmail()`: Gmail dots and `+tags`
    are stripped (`first.last+x@gmail.com` → `firstlast@gmail.com`).
  - Timestamps are always `YYYY-MM-DDTHH:MM:SS.mmmZ`. Nullable fields are
    present as `null`, never omitted.
  - Match results omit `distance` and `location.coordinates` when a dog has
    no coordinates.
- **Prisma still owns the schema.** Migrations stay in
  `backend/prisma/migrations`. `dogmate-api migrate` uses Prisma's own
  `_prisma_migrations` table, SHA-256 checksums and advisory lock (72707369),
  so the two tools are interchangeable. One deliberate difference: each
  migration runs in a transaction, and on failure it's marked rolled back so
  the next run retries it. `build.rs` embeds the SQL at compile time and
  prefers `backend-rs/migrations/` if that folder exists.
- **The Railway domain can't change.**
  `dog-mating-app-production.up.railway.app` is built into released mobile
  apps (`mobile/eas.json`). The switch-over therefore changes the *existing*
  Railway service (clear its root directory, set the config file to
  `/backend-rs/railway.json`) instead of creating a new one. Rollback:
  redeploy the last Node deployment.
- **Single instance only**, as with Node: rate-limit counters and Socket.io
  rooms are in memory.
- **Web Push is implemented by hand** (`src/services/webpush.rs`, RFC
  8291/8292 with RustCrypto). The `web-push` crate needs OpenSSL. It's tested
  against the RFC's example output.
- **socketioxide 0.18**: 0.17.x no longer compiles (an upstream crate version
  mismatch). 0.18 requires `async fn` handlers and middleware.
- **Hosting.** Railway is staying for now. The user asked about Firebase:
  Firebase alone can't run this server (Functions run Node/Python, not
  long-lived Rust or Socket.io). Google Cloud Run + Cloud SQL could run it
  (settings: max and min instances 1, CPU always allocated). But leaving
  Railway would need a new mobile release because of the built-in domain.
  Recommended path: switch to Rust on Railway first, and consider hosts later.
- **Small, documented deviations** (none visible to clients) are listed in
  `backend-rs/README.md`:
  - `contains` filters escape `%`/`_`.
  - Whole-number floats serialize as `30.0`.
  - The malformed-JSON error text differs.
  - Paths are case-sensitive and trailing slashes aren't ignored.

## Open items

1. **Staging deploy and checklist, then production.** Follow `DEPLOY.md`.
   Before the production switch, note the service's current root directory
   (probably `backend`, but unconfirmed).
2. **Bug in both backends, not fixed yet.** The user hasn't decided.
   `forgot-password` lowercases the email but doesn't `normalizeEmail()` it,
   so a Gmail user who registered as `first.last@gmail.com` (stored as
   `firstlast@gmail.com`) never gets the reset email when typing the dotted
   form. The fix is a one-line change in each `forgotPassword` handler; then
   add a contract test.
3. **Retire Node** (after a clean production run):
   - `git mv backend/prisma/migrations backend-rs/migrations`.
   - Update the Dockerfile `COPY` line and the `railway.json` `watchPatterns`.
   - Delete `backend/`.
   - Point `contract-tests` at the new migrations folder
     (`MIGRATIONS_DIR=../backend-rs/migrations`) and drop `test:node` and
     `verify:differential`. Update `verify:migrations`, which currently calls
     `npx prisma`.
   - New schema changes become hand-written SQL in
     `backend-rs/migrations/<timestamp>_<name>/migration.sql`. Don't use
     `CREATE INDEX CONCURRENTLY`.
4. **Suggested, not agreed:**
   - Point the next mobile release at a custom domain (for example
     `api.<domain>`) so future host changes don't need an app release.
   - Add CI that runs `cargo test` and `npm run test:rust`.

## Gotchas for working on `backend-rs`

- **Postgres enum columns** (`role`, `gender`, `status`): select them with
  `::text` (see the `*_COLS` constants in `models.rs`). Bind them with a cast
  such as `$1::"Gender"`. sqlx won't decode a custom enum into a `String`.
- **Column names are camelCase**, so quote them (`"ownerId"`). Tables are
  snake_case (`dogs`, `push_subscriptions`).
- **Conversation participants** live in Prisma's hidden join table
  `"_ConversationToUser"`: column `A` = conversation id, `B` = user id.
- **Timestamps** are `TIMESTAMP(3)` without a time zone, holding UTC. Write
  `js::now()` (millisecond-truncated) and serialize with `js::ser_ts`. Set
  `updatedAt` yourself on every update; Prisma used to do it automatically.
- **Narrower response shapes** use `js::pick(to_json(&row), KEYS)`; the key
  lists are in `models.rs`.
- **Handlers copy JavaScript coercion** (`truthy`, `parse_float`,
  `opt_string`, … in `js.rs`). A wrong-typed value becomes the handler's
  generic 500, as Prisma's errors did.
- **Validation sanitizers rewrite the body** (trim, normalizeEmail, phone
  cleanup) before the handler runs, as express-validator did.
- **Changing API behaviour**: update the contract test first and run it
  against both servers, unless the change is a deliberate fix.
- **The contract tests can't run against a Railway deployment.** The proxy
  rewrites `X-Forwarded-For`, so rate limits trip. Run them locally only.
