#!/usr/bin/env bash
# Fetch the exact ocrs detection/recognition models the `ocr` feature embeds.
#
# Upstream's unversioned .rten URLs can disappear (they now return HTTP 403).
# Keep the upstream first, then use an immutable community copy of the same
# bytes. Never accept different weights: every source must match the original
# SHA-256 pins below. Current official Hugging Face .rten files have different
# hashes, so substituting those would require a separate model qualification.
# Upstream advises applications to bundle/host stable model copies:
# https://github.com/robertknight/ocrs/blob/main/ocrs/examples/download-models.sh
# Mirror provenance:
# https://github.com/baras-app/ocr-models/tree/2854720fdf7218273b85010d49302765476e16fc
#
# Optional first arg: output dir (default apps/core/models).
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="${1:-$ROOT/apps/core/models}"
SOURCES=(
  "https://ocrs-models.s3-accelerate.amazonaws.com"
  "https://raw.githubusercontent.com/baras-app/ocr-models/2854720fdf7218273b85010d49302765476e16fc"
)

sha256check() {
  # macOS ships shasum but not sha256sum.
  if command -v sha256sum >/dev/null 2>&1; then
    printf '%s  %s\n' "$1" "$2" | sha256sum -c - >/dev/null 2>&1
  else
    printf '%s  %s\n' "$1" "$2" | shasum -a 256 -c - >/dev/null 2>&1
  fi
}

fetch_model() (
  # The subshell scopes cleanup to this download, including interruption/error.
  # bash 3.2 (stock macOS) has no associative arrays — keep name/sha as args.
  local name="$1" expected="$2"
  local dest="$OUT/$name.rten" base download
  if [[ -f "$dest" ]]; then
    if sha256check "$expected" "$dest"; then
      echo "ok   $dest (already present, sha256 verified)"
      return 0
    fi
    echo "bad  $dest exists but sha256 mismatch — refetching"
  fi
  # Same-directory unique temporary file makes replacement atomic and avoids
  # collisions between concurrent builds. Preserve the destination until a
  # complete replacement passes its checksum; never install a partial download.
  download="$(mktemp "$OUT/.$name.XXXXXXXX")"
  trap 'rm -f "$download"' EXIT
  trap 'exit 130' INT
  trap 'exit 143' TERM
  for base in "${SOURCES[@]}"; do
    echo "get  $base/$name.rten -> $dest"
    # Curl retries transient failures, but moves on immediately from HTTP 403.
    if ! curl -fsSL --proto '=https' --proto-redir '=https' --retry 3 \
      --connect-timeout 20 --max-time 600 -o "$download" "$base/$name.rten"; then
      echo "unavailable OCR model source: $base/$name.rten" >&2
      continue
    fi
    if ! sha256check "$expected" "$download"; then
      echo "checksum mismatch for OCR model $name from $base" >&2
      continue
    fi
    mv -f "$download" "$dest"
    echo "ok   $dest (downloaded, sha256 verified)"
    return 0
  done
  echo "could not fetch verified OCR model $name from any source" >&2
  return 1
)

main() {
  mkdir -p "$OUT"
  fetch_model text-detection f15cfb56bd02c4bf478a20343986504a1f01e1665c2b3a0ad66340f054b1b5ca
  fetch_model text-recognition e484866d4cce403175bd8d00b128feb08ab42e208de30e42cd9889d8f1735a6e
  echo "done — rebuild core with --features ocr to embed them"
}

if [[ "${BASH_SOURCE[0]}" == "$0" ]]; then
  main "$@"
fi
