#!/usr/bin/env bash
# Stage the desktop bundle inputs:
#   1. build the web SPA  -> apps/desktop/src-tauri/web/
#   2. build ledgermind-local (local-bundled PG + ocr) -> binaries/<triple>
#
# Then `npm --prefix apps/desktop run tauri -- build` produces installers.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TAURI_DIR="$ROOT/apps/desktop/src-tauri"
TRIPLE="$(rustc -vV | awk '/^host:/{print $2}')"

cd "$ROOT/apps/web"
npm run build

cd "$ROOT/apps/core"
# `local-bundled` embeds the PG archive at build time, but the build script's
# host-side dep graph has no TLS backend (upstream bug), so its releases-API
# call can never succeed. Its offline path needs an exact POSTGRESQL_VERSION
# req plus a prefetched archive in the theseus cache.
export POSTGRESQL_VERSION="${POSTGRESQL_VERSION:-=18.6.0}"
"$ROOT/scripts/fetch-pg-archive.sh"
echo ">> cargo build --release --bin ledgermind-local --features local-bundled,ocr"
CARGO_INCREMENTAL=0 cargo build --release --bin ledgermind-local --features local-bundled,ocr

# The cargo binary carries an .exe suffix on Windows hosts, and tauri expects
# the staged sidecar name to match.
EXT=""
case "$TRIPLE" in
  *windows*) EXT=".exe" ;;
esac

mkdir -p "$TAURI_DIR/binaries" "$TAURI_DIR/web"
cp "$ROOT/target/release/ledgermind-local$EXT" "$TAURI_DIR/binaries/ledgermind-local-$TRIPLE$EXT"
cp -a "$ROOT/apps/web/dist/." "$TAURI_DIR/web/"

echo ">> staged binaries/ledgermind-local-$TRIPLE$EXT and web/ — run tauri build"
