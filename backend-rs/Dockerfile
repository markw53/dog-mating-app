# syntax=docker/dockerfile:1
#
# Build context: the REPOSITORY ROOT, not backend-rs/ — the binary embeds the
# SQL migrations from backend/prisma/migrations at compile time.
#
#   docker build -f backend-rs/Dockerfile -t dogmate-api .
#
# The image runs the server by default; `dogmate-api migrate` applies pending
# migrations (Railway runs it as the pre-deploy command).

FROM rust:1.99.1-slim-bookworm AS build
WORKDIR /src/backend-rs

# Dependencies first, against a stub crate, so they're cached in their own
# layer and only rebuilt when Cargo.toml/Cargo.lock change
COPY backend-rs/Cargo.toml backend-rs/Cargo.lock ./
RUN mkdir src \
    && echo 'fn main() {}' > src/main.rs \
    && cargo build --release --locked \
    && rm -rf src

COPY backend/prisma/migrations /src/backend/prisma/migrations
COPY backend-rs/build.rs ./
COPY backend-rs/src ./src
# Make sure cargo rebuilds the real crate over the stub
RUN touch src/main.rs && cargo build --release --locked


FROM debian:bookworm-slim
# TLS roots ship inside the binary (rustls + webpki-roots); ca-certificates
# covers anything that consults the system store
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 --no-create-home app
COPY --from=build /src/backend-rs/target/release/dogmate-api /usr/local/bin/dogmate-api
USER app
ENV NODE_ENV=production
EXPOSE 5000
CMD ["dogmate-api"]
