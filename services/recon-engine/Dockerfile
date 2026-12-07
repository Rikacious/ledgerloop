# syntax=docker/dockerfile:1

# ---- build stage ------------------------------------------------------------
# Rust version >= 1.94 (sqlx 0.9 minimum). Kept in step with the local toolchain.
FROM rust:1.100-bookworm AS build
WORKDIR /app
COPY . .
# BuildKit cache mounts keep the crate registry and target/ between builds, so
# a code-only change doesn't recompile every dependency. target/ is a cache
# mount (not part of the image), so the binary is copied out in the same step.
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/app/target \
    cargo build --release --locked --bin recon-engine \
    && cp target/release/recon-engine /usr/local/bin/recon-engine

# ---- runtime stage ----------------------------------------------------------
FROM debian:bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 --no-create-home app
COPY --from=build /usr/local/bin/recon-engine /usr/local/bin/recon-engine
USER app
EXPOSE 8080
ENTRYPOINT ["/usr/local/bin/recon-engine"]
