#!/usr/bin/env bash
# The Node runtime the desktop app bundles to run the agent host: one official
# release, verified against its pinned SHA-256, staged as a Tauri sidecar.
#
#   scripts/fetch-agent-node.sh <target-triple> <destination-file>
set -euo pipefail

NODE_VERSION="24.23.0"
TRIPLE="${1:?target triple}"
OUT="${2:?destination file}"
BASE="https://nodejs.org/dist/v${NODE_VERSION}"

# Hashes from the release's SHASUMS256.txt. A new version needs all four.
case "$TRIPLE" in
  aarch64-apple-darwin)
    FILE="node-v${NODE_VERSION}-darwin-arm64.tar.gz"; MEMBER="node-v${NODE_VERSION}-darwin-arm64/bin/node"
    SHA=fceeebf57c1f4f18aa6aa92114e60e3a55fa8a31210fffac52a2886b24a957c6 ;;
  x86_64-apple-darwin)
    FILE="node-v${NODE_VERSION}-darwin-x64.tar.gz"; MEMBER="node-v${NODE_VERSION}-darwin-x64/bin/node"
    SHA=fea7684ed898b204119a840a8283e7062eb61c5a185c1965996d2ebfc36ef666 ;;
  x86_64-unknown-linux-gnu)
    FILE="node-v${NODE_VERSION}-linux-x64.tar.gz"; MEMBER="node-v${NODE_VERSION}-linux-x64/bin/node"
    SHA=87245483164e626bcc267117435d5642609c53df37a26cc51d9545cc9956b49a ;;
  x86_64-pc-windows-msvc)
    FILE="win-x64/node.exe"; MEMBER=""
    SHA=1a86b01b32f129527aaf4226c334a8f75a0d318fd021c9f05112f3b8bac08c25 ;;
  *) echo "no pinned Node runtime for $TRIPLE" >&2; exit 1 ;;
esac

CACHE="${LEDGERMIND_NODE_CACHE:-$HOME/.cache/ledgermind/node}"
ARCHIVE="$CACHE/v${NODE_VERSION}-$TRIPLE-$(basename "$FILE")"

sha256check() {
  if command -v sha256sum >/dev/null 2>&1; then
    echo "$1  $2" | sha256sum -c - >/dev/null 2>&1
  else
    echo "$1  $2" | shasum -a 256 -c - >/dev/null 2>&1
  fi
}

mkdir -p "$CACHE"
if ! { [[ -f "$ARCHIVE" ]] && sha256check "$SHA" "$ARCHIVE"; }; then
  trap 'rm -f "$ARCHIVE.tmp"' EXIT
  curl -fsSL --retry 3 --connect-timeout 20 --max-time 600 -o "$ARCHIVE.tmp" "$BASE/$FILE"
  sha256check "$SHA" "$ARCHIVE.tmp" || { echo "checksum mismatch for Node $NODE_VERSION ($TRIPLE)" >&2; exit 1; }
  mv "$ARCHIVE.tmp" "$ARCHIVE"
fi

mkdir -p "$(dirname "$OUT")"
if [[ -n "$MEMBER" ]]; then
  tar -xzf "$ARCHIVE" -O "$MEMBER" > "$OUT"
else
  cp "$ARCHIVE" "$OUT"
fi
chmod 755 "$OUT"
echo ">> staged Node $NODE_VERSION as $OUT"
