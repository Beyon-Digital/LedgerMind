#!/usr/bin/env bash
# Build the installers of one or more editions from the staged runtime, prove
# what a finished app can and cannot run, and collect the installers.
#
#   scripts/desktop-bundle.sh <platform> <target> <edition>...
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PLATFORM="${1:?platform}"
TARGET="${2:?rust target}"
shift 2
(($# > 0)) || { echo "name at least one edition" >&2; exit 1; }
BUNDLE="$ROOT/apps/desktop/src-tauri/target/$TARGET/release/bundle"
LOG="${RUNNER_TEMP:-${TMPDIR:-/tmp}}/desktop-build.log"
cd "$ROOT"

build() {
  npm -w @finops/desktop run build -- --edition "$1"
}

# On a macOS runner the disk image step can fail with hdiutil "Resource busy"
# while Spotlight is still indexing the build volume, or a previous attempt's
# image is still mounted. When that is the only thing that went wrong, detach
# and try again.
build_on_macos() {
  local attempt volume
  for attempt in 1 2 3; do
    if build "$1" 2>&1 | tee "$LOG"; then
      return 0
    fi
    grep -q "Resource busy" "$LOG" || return 1
    echo "::warning::hdiutil reported 'Resource busy' (attempt $attempt of 3); detaching and retrying"
    for volume in /Volumes/dmg.* /Volumes/LedgerMind*; do
      if [[ -e "$volume" ]]; then hdiutil detach -force "$volume" || true; fi
    done
    sleep 20
  done
  return 1
}

# The bundler signs every program with the hardened runtime, which takes rights
# away that the staged ones had. Run them from the finished app.
check_macos_app() {
  local apps=("$BUNDLE"/macos/*.app) programs answer
  [[ ${#apps[@]} -eq 1 && -d "${apps[0]}" ]] || { echo "expected one finished app in $BUNDLE/macos" >&2; return 1; }
  programs="${apps[0]}/Contents/MacOS"
  scripts/check-desktop-links.sh "$programs"/*
  answer="$(echo '{"op":"none"}' | "$programs/ledgermind-agent-node" "${apps[0]}/Contents/Resources/books/books.mjs")"
  [[ "$answer" == *'Unknown request'* ]] || { echo "the bundled Node does not run: $answer" >&2; return 1; }
  "$programs/ledgermind-local" --version
  "$programs/agent-browser" --version
  codesign --verify --deep --strict "${apps[0]}"
}

if [[ "$PLATFORM" == macos-* ]]; then
  # A certificate for development or the App Store is refused on other people's
  # Macs, like none at all, and says less clearly why.
  case "${APPLE_SIGNING_IDENTITY:-}" in
    'Apple Development'* | 'Apple Distribution'* | 'Mac Developer'* | 'iPhone '* | '3rd Party Mac'*)
      echo '::warning::The signing identity is not a Developer ID Application one; signing ad hoc instead.'
      unset APPLE_CERTIFICATE APPLE_CERTIFICATE_PASSWORD APPLE_ID APPLE_PASSWORD APPLE_TEAM_ID
      export APPLE_SIGNING_IDENTITY=-
      ;;
  esac
  sudo mdutil -a -i off || true
fi
for edition in "$@"; do
  echo ">> $edition for $PLATFORM"
  if [[ "$PLATFORM" == macos-* ]]; then
    build_on_macos "$edition"
    check_macos_app
  else
    build "$edition"
  fi
  node scripts/desktop-artifacts.mjs collect "$PLATFORM" "$TARGET" "$edition"
done
