# Deploying the Rust API

How to move production from the Node backend to `backend-rs` on Railway,
with a staging check first and a way back at every step.

## What's already in place

| File | Purpose |
|---|---|
| `backend-rs/Dockerfile` | Two-stage build (Rust 1.99.1 → `debian:bookworm-slim`). Build context is the **repo root**, because the binary embeds `backend/prisma/migrations`. |
| `backend-rs/railway.json` | Dockerfile builder; pre-deploy `dogmate-api migrate`; health check on `/`. Only rebuilds when `backend-rs/**` or the migrations change. |
| `dogmate-api migrate` | Replaces `npx prisma migrate deploy`. It shares Prisma's `_prisma_migrations` history and advisory lock, so the two can be swapped freely in either direction. |

## Constraints

- **The domain must not change.** The mobile builds point at
  `https://dog-mating-app-production.up.railway.app` (`mobile/eas.json`), so
  the Rust API has to serve that domain. That's  why the plan switches the
  existing service over instead of adding a new  one.
- **The database stays shared and unchanged.** Both servers read and write it
  identically, so switching back and forth needs  no data migration.
- **Run one instance only**, as with Node today. Rate-limit counters and
  Socket.io rooms are kept in memory.

## 1. Staging

1. In the Railway project, create a `staging` environment (*Environments →
   New → Duplicate production*). It gets its own copy of each service and an
   empty Postgres.
2. In staging, open the API service's **Settings**:
   - **Source → Root Directory**: clear it. It's probably `backend` now;
     note the old value for rollback.
   - **Config-as-code → Railway config file**: `/backend-rs/railway.json`.
3. Check the staging variables. They need the same names as production:
   `DATABASE_URL` (referencing the staging Postgres), `JWT_SECRET`,
   `FRONTEND_URL`, and the SMTP, VAPID, Cloudinary and Discord variables for
   whichever integrations you want to test. `NODE_ENV=production` is already
   set in the image.
4. Deploy. The pre-deploy step creates the schema on the empty database. The
   deploy logs should show `Applied migration` six times, then
   `Server started`.
5. Point a staging copy of the frontend at it (`NEXT_PUBLIC_API_URL`,
   `NEXT_PUBLIC_SOCKET_URL`), or a mobile dev build (`EXPO_PUBLIC_API_URL`,
   `EXPO_PUBLIC_SOCKET_URL`).

### Check the integrations the tests can't reach

The contract tests cover the API itself. These need real credentials, so
check each one by hand on staging:

- [ ] Upload an avatar and dog photos → images appear (Cloudinary)
- [ ] Forgot password → email arrives and the link resets the password (SMTP)
- [ ] Register a user and list a dog → admin notification arrives (Discord / admin email)
- [ ] Create a dog **without** picking a map location → it gets coordinates (postcodes.io / Nominatim)
- [ ] Chat between two accounts → messages appear live (Socket.io)
- [ ] With the recipient's browser tab closed → web push notification arrives (VAPID)
- [ ] With the mobile app in the background → Expo push arrives
- [ ] Log in, then redeploy → you're still logged in (sessions survive)

Don't point the contract-test suite at a Railway deployment. Railway's proxy
adds the real client IP to `X-Forwarded-For`, so the suite's per-test IPs are
ignored and it runs into the rate limits. Keep it for local runs and CI.

## 2. Production switch-over

1. Optional: take a database backup (Railway Postgres → *Backups*). Nothing in
   this switch writes to the schema (the migration step will be a no-op),
   but it's cheap insurance.
2. In **production**, open the API service's settings and make the same two
   changes as on staging: clear the root directory, and set the config file
   to `/backend-rs/railway.json`.
3. Deploy. In the logs, expect `No pending migrations`, then
   `Server started`. Existing users stay logged in, because tokens and
   password hashes carry over unchanged.
4. Smoke-test production: log in on web and mobile, browse dogs, send a
   message.

### Rolling back

Either redeploy the last Node deployment from the service's *Deployments*
tab, or revert the two settings (restore the old root directory, clear the
config file path) and redeploy. No data changes are needed either way.

## 3. Afterwards

Once the Rust API has run cleanly for a while:

- **Make `backend-rs` the home of the migrations:**
  `git mv backend/prisma/migrations backend-rs/migrations`. `build.rs`
  automatically prefers `backend-rs/migrations`. Then change the Dockerfile
  `COPY` line and the `watchPatterns` to match, and delete `backend/`.
- **Write new schema changes as SQL files** in a new
  `backend-rs/migrations/<timestamp>_<name>/migration.sql` directory (Prisma
  no longer generates them). Avoid statements that can't run inside a
  transaction, such as `CREATE INDEX CONCURRENTLY`.
- **Point `contract-tests` at the new migrations folder**
  (`MIGRATIONS_DIR=../backend-rs/migrations`) and drop its `test:node` script.
