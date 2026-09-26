#!/usr/bin/env bash
# Fetch the ocrs detection/recognition models the `ocr` feature embeds.
#
# Upstream publishes the default models at ocrs-models.s3-accelerate.amazonaws.com
# (see https://github.com/robertknight/ocrs — "Pre-trained models"). They are
# the same files `ocrs-cli` downloads at install time. Downloads are verified
# against the pinned sha256s below so a tampered mirror fails loudly.
#
# Optional first arg: output dir (default apps/core/models).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="${1:-$ROOT/apps/core/models}"
BASE="https://ocrs-models.s3-accelerate.amazonaws.com"

declare -A SHA256=(
  [text-detection]="f15cfb56bd02c4bf478a20343986504a1f01e1665c2b3a0ad66340f054b1b5ca"
  [text-recognition]="e484866d4cce403175bd8d00b128feb08ab42e208de30e42cd9889d8f1735a6e"
)

sha256check() {
  # macOS ships shasum but not sha256sum.
  if command -v sha256sum >/dev/null 2>&1; then
    echo "$1  $2" | sha256sum -c - >/dev/null 2>&1
  else
    echo "$1  $2" | shasum -a 256 -c - >/dev/null 2>&1
  fi
}

mkdir -p "$OUT"
for name in text-detection text-recognition; do
  dest="$OUT/$name.rten"
  if [[ -f "$dest" ]]; then
    if sha256check "${SHA256[$name]}" "$dest"; then
      echo "ok   $dest (already present, sha256 verified)"
      continue
    fi
    echo "bad  $dest exists but sha256 mismatch — refetching"
    rm -f "$dest"
  fi
  echo "get  $BASE/$name.rten -> $dest"
  curl -fsSL --retry 3 -o "$dest.tmp" "$BASE/$name.rten"
  sha256check "${SHA256[$name]}" "$dest.tmp"
  mv "$dest.tmp" "$dest"
done
echo "done — rebuild core with --features ocr to embed them"
