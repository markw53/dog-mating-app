# DogMate API contract tests

Black-box tests for the backend's public behaviour: HTTP status codes, exact
response shapes, error messages, auth rules and Socket.io events. They talk to
the server only over the network, so the same suite can check the current
Node/Express backend and any replacement, such as a Rust port.

## Running

```bash
npm install
npm run test:node        # builds ../backend and runs the suite against it
```

No database setup is needed. The suite starts a throwaway Postgres
(`embedded-postgres`), applies `../backend/prisma/migrations/*/migration.sql`
in order, starts the server on a free port and deletes everything afterwards.
Server output goes to `.server.log`.

### Against another implementation

```bash
SERVER_CMD='cargo run --release' SERVER_CWD=../backend-rs npx vitest run
```

The server gets these environment variables: `PORT`, `DATABASE_URL`, `JWT_SECRET`,
`FRONTEND_URL`, `NODE_ENV=test`. Every outbound integration (SMTP, Discord,
VAPID, Cloudinary) is set to an empty string.

### Other options

| Variable | Effect |
|---|---|
| `TEST_DATABASE_URL` | Use this Postgres instead of the embedded one. The database name must contain `test`, because its `public` schema is **dropped and recreated**. |
| `API_URL` + `DATABASE_URL` + `JWT_SECRET` | Skip startup and test a server that is already running, for example under a file watcher. |
| `MIGRATIONS_DIR` | Migration folder to apply (default `../backend/prisma/migrations`). |

Run one file with `npx vitest run tests/dogs.test.ts` plus the variables above.

## What the suite pins down

- **Exact key sets** for every response object (`lib/shapes.ts`). Nullable
  fields must be present as `null`, not left out. Password hashes must never
  appear.
- **Dates** use JavaScript's `toJSON` format, `2026-01-15T00:00:00.000Z`:
  milliseconds and a literal `Z`.
- **Enums**: raw responses use uppercase (`MALE`, `PENDING`, `USER`). The
  matching endpoint returns lowercase plus a legacy `_id`.
- **Error bodies**: most errors are `{ success: false, message }`, but several
  handlers return a bare `{ message }`. Both are pinned as they are today.
  Validation errors also include an `errors` array, which is only checked for
  being an array because no client reads it.
- **Auth**: HS256 JWTs carrying `{ id }` with a 7-day expiry. Any token signed
  with `JWT_SECRET` is accepted, so existing sessions keep working after a
  switch-over. Email normalisation follows express-validator's
  `normalizeEmail()`, which lowercases addresses and **removes dots and `+tags`
  from Gmail addresses**.
- **Client IP** comes from `X-Forwarded-For` (one trusted proxy hop). Rate
  limits are 20 per 15 minutes per IP for login, register and password reset
  combined, and 300 per 15 minutes per IP for everything under `/api`.
- **Socket.io**: the JWT goes in `auth.token`. Connection errors read
  `Authentication required` or `Invalid token`. `newMessage` reaches every
  socket the receiver has open, and its payload is identical to the REST
  response's `message`.
- **Business rules**: moderation flow, match scoring (`tests/matching.test.ts`
  includes worked examples), favourite counters, review averages to one
  decimal place, pagination clamping.

## Deliberately not covered

- Successful image and avatar uploads (these need Cloudinary). The guards that
  run before the upload are covered.
- Actual push, email and webhook delivery. The suite only checks registration
  endpoints and never causes a push to be sent.
- Geocoding. Every fixture sends coordinates so the server never calls
  postcodes.io or Nominatim.

## Current behaviour you might want to change in a port

Each of these is pinned as it is today. If a port changes one on purpose,
update the matching test:

- Approving or rejecting an unknown dog id returns **500**, not 404
  (`admin.test.ts`).
- Some handlers include `success: false` in error bodies and others don't
  (`expectError` vs `expectBareError`).
- The Gmail dot and `+tag` stripping.
