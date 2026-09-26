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
echo ">> cargo build --release --bin ledgermind-local --features local-bundled,ocr"
CARGO_INCREMENTAL=0 cargo build --release --bin ledgermind-local --features local-bundled,ocr

mkdir -p "$TAURI_DIR/binaries" "$TAURI_DIR/web"
cp "$ROOT/target/release/ledgermind-local" "$TAURI_DIR/binaries/ledgermind-local-$TRIPLE"
cp -a "$ROOT/apps/web/dist/." "$TAURI_DIR/web/"

echo ">> staged binaries/ledgermind-local-$TRIPLE and web/ — run tauri build"
