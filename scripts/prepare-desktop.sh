#!/usr/bin/env bash
# Stage the desktop bundle inputs:
#   1. build the web SPA  -> apps/desktop/src-tauri/web/
#   2. build ledgermind-local (local-bundled PG + ocr) -> binaries/<triple>
#   3. stage the agent host, agent-browser and its Node runtime
#
# Then `npm -w @finops/desktop run build` produces installers.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TAURI_DIR="$ROOT/apps/desktop/src-tauri"
cd "$ROOT/apps/core"
TRIPLE="${CARGO_BUILD_TARGET:-$(rustc --print host-tuple)}"
# `local-bundled` embeds the PG archive at build time, but the build script's
# host-side dep graph has no TLS backend (upstream bug), so its releases-API
# call can never succeed. Its offline path needs an exact POSTGRESQL_VERSION
# req plus a prefetched archive in the theseus cache.
export POSTGRESQL_VERSION="${POSTGRESQL_VERSION:-=18.6.0}"
export CARGO_BUILD_TARGET="$TRIPLE"
# Built in, not linked: the crate that unpacks PostgreSQL otherwise takes the
# build machine's own liblzma (Homebrew's on macOS), and the app would not start
# on a computer without it.
export LZMA_API_STATIC=1
"$ROOT/scripts/fetch-pg-archive.sh"
# Desktop packages promise on-device extraction. Fail the package build if
# the pinned models cannot be acquired rather than shipping an OCR-less app.
"$ROOT/scripts/fetch-ocr-models.sh"

cd "$ROOT"
npm -w @finops/web run build

cd "$ROOT/apps/core"
# Upstream 0.21.0 reuses any archive already in OUT_DIR without comparing
# POSTGRESQL_VERSION. Invalidate only that package so a restored target cache
# cannot bypass the archive/checksum we just verified. Other crates stay warm.
CARGO_INCREMENTAL=0 cargo clean --locked --package postgresql_embedded --release \
  --target "$TRIPLE" --target-dir "$ROOT/target"
echo ">> cargo build --release --locked --target $TRIPLE --bin ledgermind-local --features local-bundled,ocr"
CARGO_INCREMENTAL=0 cargo build --release --locked --target "$TRIPLE" \
  --target-dir "$ROOT/target" --bin ledgermind-local --features local-bundled,ocr

# The cargo binary carries an .exe suffix on Windows hosts, and tauri expects
# the staged sidecar name to match.
EXT=""
case "$TRIPLE" in
  *windows*) EXT=".exe" ;;
esac

test -s "$ROOT/target/$TRIPLE/release/ledgermind-local$EXT"
"$ROOT/scripts/check-desktop-links.sh" "$ROOT/target/$TRIPLE/release/ledgermind-local$EXT"
test -s "$ROOT/apps/web/dist/index.html"
# A rebuild must not retain old hashed SPA assets or a stale sidecar from
# another target. These are generated staging inputs, never user data.
rm -rf "$TAURI_DIR/binaries" "$TAURI_DIR/web"
mkdir -p "$TAURI_DIR/binaries" "$TAURI_DIR/web"
cp "$ROOT/target/$TRIPLE/release/ledgermind-local$EXT" "$TAURI_DIR/binaries/ledgermind-local-$TRIPLE$EXT"
cp -a "$ROOT/apps/web/dist/." "$TAURI_DIR/web/"

# Copilot on this computer (ADR-0016): the agent host, agent-browser and a
# pinned Node runtime to run it.
bash "$ROOT/scripts/stage-desktop-agent.sh" "$TRIPLE"
bash "$ROOT/scripts/fetch-agent-node.sh" "$TRIPLE" "$TAURI_DIR/binaries/ledgermind-agent-node-$TRIPLE$EXT"

echo ">> staged binaries/ledgermind-local-$TRIPLE$EXT and web/ — run npm -w @finops/desktop run build"
