#!/usr/bin/env bash
# Stage what `npm -w @finops/desktop run dev` needs, from this workspace, with
# debug builds and nothing downloaded beyond dependencies. The runtime fetches
# PostgreSQL on its first start. Not for packaging: use prepare-desktop.sh.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TAURI_DIR="$ROOT/apps/desktop/src-tauri"
TRIPLE="$(rustc --print host-tuple)"
cd "$ROOT"

npm -w @finops/web run build
(cd apps/core && CARGO_INCREMENTAL=0 cargo build --locked --features local \
  --bin ledgermind-local --bin ledgermind-mcp)

rm -rf "$TAURI_DIR/binaries" "$TAURI_DIR/web"
mkdir -p "$TAURI_DIR/binaries" "$TAURI_DIR/web"
bash scripts/stage-desktop-agent.sh "$TRIPLE"
cp target/debug/ledgermind-local "$TAURI_DIR/binaries/ledgermind-local-$TRIPLE"
cp -a apps/web/dist/. "$TAURI_DIR/web/"
# The developer's own Node, through a shim (a package manager's build is not
# relocatable, so it cannot be copied).
printf '#!/bin/sh\nexec "%s" "$@"\n' "$(command -v node)" > "$TAURI_DIR/binaries/ledgermind-agent-node-$TRIPLE"
chmod 755 "$TAURI_DIR/binaries/ledgermind-agent-node-$TRIPLE"

echo ">> staged for tauri dev ($TRIPLE)"
