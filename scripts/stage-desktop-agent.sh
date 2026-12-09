#!/usr/bin/env bash
# Stage the agent host into the Tauri bundle inputs: its bundled script and the
# `agent-browser` native binary for the target. The Node sidecar is staged by
# the caller (pinned release for packages, the developer's own for `tauri dev`).
#
#   scripts/stage-desktop-agent.sh <target-triple>
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TAURI_DIR="$ROOT/apps/desktop/src-tauri"
TRIPLE="${1:?target triple}"
EXT=""
case "$TRIPLE" in
  aarch64-apple-darwin) PACKAGE=cli-darwin-arm64 ;;
  x86_64-apple-darwin) PACKAGE=cli-darwin-x64 ;;
  x86_64-unknown-linux-gnu) PACKAGE=cli-linux-x64-gnu ;;
  x86_64-pc-windows-msvc) PACKAGE=cli-win32-x64-msvc; EXT=".exe" ;;
  *) echo "no agent-browser build for $TRIPLE" >&2; exit 1 ;;
esac

npm -w @finops/agent-host run build

BROWSER="$ROOT/node_modules/@agent-browser/$PACKAGE/bin/agent-browser$EXT"
test -s "$BROWSER" || { echo "missing $BROWSER: run npm ci" >&2; exit 1; }

rm -rf "$TAURI_DIR/agent-host"
mkdir -p "$TAURI_DIR/agent-host" "$TAURI_DIR/binaries"
cp "$ROOT/packages/agent-host/dist/agent-host.mjs" "$TAURI_DIR/agent-host/"
cp "$BROWSER" "$TAURI_DIR/binaries/agent-browser-$TRIPLE$EXT"
chmod 755 "$TAURI_DIR/binaries/agent-browser-$TRIPLE$EXT"
