# DogMate API (Rust)

A port of [`../backend`](../backend) (Node/Express/Prisma) to Rust, using
axum, sqlx and socketioxide. It serves the same REST API and Socket.io events
against the same Postgres schema. Clients don't need any changes, and existing
passwords and login tokens keep working.

## Status

- All 228 [contract tests](../contract-tests) pass, the same suite the Node
  backend passes.
- A side-by-side run with both servers on one database gave identical JSON
  from 20 read endpoints. Passwords and tokens created by either server work
  in the other.
- 23 unit tests cover the parts the contract tests can't reach: Web Push
  encryption (checked against RFC 8291's example), bcryptjs hash
  compatibility, the phone and email validation rules, and JavaScript number
  parsing.

Never exercised against real services: Cloudinary uploads, SMTP, Discord
webhooks, real Web Push and Expo push delivery, and geocoding
(postcodes.io and Nominatim). Check them on a staging deployment before
switching over.

## Running

```bash
DATABASE_URL=postgresql://... JWT_SECRET=... cargo run
```

It reads the same environment variables as the Node backend, and a `.env`
file if one is present:

| Variable | Notes |
|---|---|
| `DATABASE_URL`, `JWT_SECRET` | Required. Use the same `JWT_SECRET` as the Node backend so existing sessions stay valid. |
| `PORT` | Default 5000 |
| `FRONTEND_URL` | CORS and Socket.io origin; default `http://localhost:3000` |
| `NODE_ENV=production` (or `APP_ENV=production`) | Generic error messages and JSON logs |
| `SMTP_HOST`, `SMTP_PORT`, `SMTP_USER`, `SMTP_PASS`, `NOTIFY_FROM`, `ADMIN_EMAIL` | Email (implicit TLS on port 465, otherwise STARTTLS when offered) |
| `DISCORD_WEBHOOK_URL` | Admin notifications |
| `VAPID_PUBLIC_KEY`, `VAPID_PRIVATE_KEY`, `VAPID_SUBJECT` | Web Push (same key format as `npx web-push generate-vapid-keys`) |
| `CLOUDINARY_CLOUD_NAME`, `CLOUDINARY_API_KEY`, `CLOUDINARY_API_SECRET` | Image uploads |
| `RUST_LOG` | Log filter, default `info,sqlx=warn` |

### Migrations

```bash
DATABASE_URL=postgresql://... cargo run -- migrate
```

This applies pending migrations from `../backend/prisma/migrations`, which
are embedded in the binary at build time. It keeps Prisma's
`_prisma_migrations` history and checksums and takes the same advisory lock,
so it's interchangeable with `npx prisma migrate deploy`: either tool sees
the other's work as already applied. Each migration runs in a transaction,
so a failure leaves nothing half-applied, and the next run retries it.

Deployment and the switch-over plan are in [DEPLOY.md](DEPLOY.md).

## Testing

```bash
cargo test                            # unit tests
cd ../contract-tests && npm run test:rust   # full API contract suite
```

## Layout

| Path | Contents |
|---|---|
| `src/main.rs` | Router, middleware order, startup, `migrate` subcommand |
| `src/migrate.rs`, `build.rs` | Prisma-compatible migration runner; embeds the SQL files |
| `src/routes/` | One module per Express controller |
| `src/models.rs` | Row types. Postgres enums are selected as `::text`; Prisma's camelCase columns are quoted |
| `src/validation/` | express-validator rules, including validator.js's `isEmail`, `normalizeEmail`, `isMobilePhone` (patterns generated from validator@13.15.26) and `isISO8601` |
| `src/js.rs` | JavaScript coercion rules the handlers relied on (`Boolean(x)`, `parseFloat`, `x \|\| null`) and the `Date#toJSON` timestamp format |
| `src/http/` | Body/auth/upload extractors, rate limiting, helmet's headers, client IP |
| `src/services/` | Matching, geocoding, Cloudinary, email, Web Push, Expo push |
| `src/socket.rs` | Socket.io auth and per-user rooms |

## Differences from the Node backend

These are deliberate and don't affect any client:

- **`contains` filters escape `%` and `_`.** A search for `50%` matches that
  text literally. Prisma passed them through as wildcards.
- **Web Push is implemented directly** (RFC 8291/8292 with RustCrypto)
  instead of using a library, so the build doesn't need OpenSSL.
- **JSON numbers**: whole-number floats serialize as `30.0` rather than `30`.
  They parse to the same value in every JSON client.
- **Malformed-JSON error messages** come from serde rather than V8, so the
  wording differs. The status (400) and shape are the same.
- **Routing**: paths are case-sensitive and trailing slashes aren't ignored.
  Express ignored both by default. A search of the web and mobile code found
  no API paths with trailing slashes or capital letters.
