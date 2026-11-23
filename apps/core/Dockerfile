# syntax=docker/dockerfile:1.7
# Unified FinOps Core — release build (static toolchain, slim runtime).
#
# OCR: the hosted image is built with the `ocr` feature, which embeds the two
# pinned ocrs models from apps/core/models/*.rten (gitignored, so they must be
# fetched before the build: `scripts/fetch-ocr-models.sh`, then
# `docker compose build`). build.rs only enables the embedded models when both
# files exist, so without this guard a missing model would silently produce an
# image whose extraction answers OCR_MODELS_UNAVAILABLE. The guard stage fails
# the build instead, and the build stage consumes its verified copy.
FROM debian:trixie-slim AS ocr-models
WORKDIR /models
COPY models/ ./
RUN test -s text-detection.rten && test -s text-recognition.rten \
      && sha256sum -c SHA256SUMS \
    || { echo "OCR models missing or not matching models/SHA256SUMS: run scripts/fetch-ocr-models.sh first" >&2; exit 1; }

FROM rust:1.97.1-slim AS build
WORKDIR /build
RUN apt-get update && apt-get install -y pkg-config libssl-dev && rm -rf /var/lib/apt/lists/*
COPY . .
COPY --from=ocr-models /models/ ./models/
ENV CARGO_INCREMENTAL=0
# apps/core/.cargo/config.toml pins a host-only target-dir; override it so the
# release binary lands in /target, where the cp steps below expect it.
ENV CARGO_TARGET_DIR=/target
# The dsir/Arrow dependency graph is large; limiting release compilation
# parallelism keeps Docker Desktop's temporary filesystem from exhausting its
# disk while retaining the slim release profile.
ENV CARGO_BUILD_JOBS=1
RUN --mount=type=cache,id=ledgermind-cargo-registry,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,id=ledgermind-cargo-git,target=/usr/local/cargo/git,sharing=locked \
    --mount=type=cache,id=ledgermind-core-target,target=/target,sharing=locked \
    cargo build --release --bin core --bin core-worker --features ocr --jobs "${CARGO_BUILD_JOBS}" \
    && cp /target/release/core /build/core \
    && cp /target/release/core-worker /build/core-worker

FROM debian:trixie-slim
RUN apt-get update && apt-get install -y ca-certificates && rm -rf /var/lib/apt/lists/*
COPY --from=build /build/core /usr/local/bin/core
# The supervised finance worker (HC05 claims dispatcher) ships in the same
# image — the compose `worker` service re-points the entrypoint at it.
COPY --from=build /build/core-worker /usr/local/bin/core-worker
# NOTE: apps/core/.cargo/config.toml redirects target-dir outside the crate,
# so the release binary lands in /target even though CARGO_HOME workdir is /build.
EXPOSE 8000
ENTRYPOINT ["/usr/local/bin/core"]
