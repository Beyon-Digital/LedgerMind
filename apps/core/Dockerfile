# syntax=docker/dockerfile:1.7
# Unified FinOps Core — release build (static toolchain, slim runtime).
FROM rust:1.97.1-slim AS build
WORKDIR /build
RUN apt-get update && apt-get install -y pkg-config libssl-dev && rm -rf /var/lib/apt/lists/*
COPY . .
# The Cargo path dependency resolves to /Py-mono from /build. This named
# context is supplied by docker-compose.yml and contains the canonical SDK.
COPY --from=py-mono /sdk/auth/rust /Py-mono/sdk/auth/rust
ENV CARGO_INCREMENTAL=0
# The dsir/Arrow dependency graph is large; limiting release compilation
# parallelism keeps Docker Desktop's temporary filesystem from exhausting its
# disk while retaining the slim release profile.
ENV CARGO_BUILD_JOBS=1
RUN --mount=type=cache,id=ledgermind-cargo-registry,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,id=ledgermind-cargo-git,target=/usr/local/cargo/git,sharing=locked \
    --mount=type=cache,id=ledgermind-core-target,target=/target,sharing=locked \
    cargo build --release --bin core --jobs "${CARGO_BUILD_JOBS}" \
    && cp /target/release/core /build/core

FROM debian:trixie-slim
RUN apt-get update && apt-get install -y ca-certificates && rm -rf /var/lib/apt/lists/*
COPY --from=build /build/core /usr/local/bin/core
# NOTE: apps/core/.cargo/config.toml redirects target-dir outside the crate,
# so the release binary lands in /target even though CARGO_HOME workdir is /build.
EXPOSE 8000
ENTRYPOINT ["/usr/local/bin/core"]
