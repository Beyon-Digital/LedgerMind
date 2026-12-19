#!/usr/bin/env bash
# Public-repo hygiene guard. This repository is public: no payments code, keys,
# internal addresses, environment files or personal addresses may be added.
# Usage: scripts/public-hygiene-check.sh <base-ref>
# Exits 1 and prints "PUBLIC-REPO-BLOCKED: <rule> <file>" for every violation,
# and 2 when it cannot tell (an unknown base): it never reports "clean" blind.
# A line that is a deliberate test fixture can carry `public-hygiene: allow`.
set -euo pipefail

base="${1:?usage: public-hygiene-check.sh <base-ref>}"
status=0

block() {
  echo "PUBLIC-REPO-BLOCKED: $1 $2"
  status=1
}

if ! git rev-parse --verify --quiet "$base^{commit}" >/dev/null; then
  echo "PUBLIC-REPO-BLOCKED: unknown-base $base (fetch it, e.g. git fetch origin main)"
  exit 2
fi

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

# Added and renamed files, by name.
git diff --name-only --diff-filter=AR "$base"...HEAD > "$work/names"
while IFS= read -r file; do
  [ -z "$file" ] && continue
  lower="$(printf '%s' "$file" | tr '[:upper:]' '[:lower:]')"
  case "$lower" in
    *payments*|*billing-service*) block "payments-or-billing-path" "$file" ;;
  esac
  name="${file##*/}"
  case "$name" in
    .env.example) ;;
    .env|.env.*) block "environment-file" "$file" ;;
    *.pem|*.key|*.p12|*.pfx|id_rsa|id_rsa.*|id_ed25519|id_ed25519.*) block "key-file" "$file" ;;
  esac
done < "$work/names"

# Added lines. The auth issuer is a public, browser-facing address and is
# allowed; every other beyondigital.in host and address is not.
git diff --unified=0 "$base"...HEAD > "$work/diff"
current=""
while IFS= read -r line; do
  case "$line" in
    "+++ b/"*) current="${line#+++ b/}"; continue ;;
    "+++"*|"---"*) continue ;;
    "+"*) ;;
    *) continue ;;
  esac
  text="${line#+}"
  case "$text" in *"public-hygiene: allow"*) continue ;; esac
  if printf '%s' "$text" | grep -Eiq '[A-Za-z0-9_]*(api[_-]?key|account[_-]?key|secret|token|password|passwd|private[_-]?key)"?[[:space:]]*[:=][[:space:]]*["'"'"']?[A-Za-z0-9_/+=-]{16,}'; then
    block "secret-assignment" "$current"
  fi
  if printf '%s' "$text" | grep -Eq 'BEGIN [A-Z ]*PRIVATE KEY'; then
    block "private-key-block" "$current"
  fi
  if printf '%s' "$text" | grep -Eio '[a-z0-9.-]+\.beyondigital\.in' | grep -Eivq '^auth\.beyondigital\.in$'; then
    block "internal-host" "$current"
  fi
  if printf '%s' "$text" | grep -Eiq '[A-Za-z0-9._%+-]+@beyondigital\.in'; then
    block "personal-address" "$current"
  fi
done < "$work/diff"

exit "$status"
