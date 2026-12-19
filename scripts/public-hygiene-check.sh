#!/usr/bin/env bash
# Public-repo hygiene guard. This repository is public: no payments code, keys,
# internal addresses, environment files or personal addresses may be added.
# Usage: scripts/public-hygiene-check.sh <base-ref>
# Exits 1 and prints "PUBLIC-REPO-BLOCKED: <rule> <file>" for every violation.
set -euo pipefail

base="${1:?usage: public-hygiene-check.sh <base-ref>}"
status=0

block() {
  echo "PUBLIC-REPO-BLOCKED: $1 $2"
  status=1
}

# Rules about added file names.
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
  esac
done < <(git diff --name-only --diff-filter=A "$base"...HEAD)

# Rules about added lines. The auth issuer is a public, browser-facing address
# and is allowed; every other beyondigital.in host and address is not.
current=""
while IFS= read -r line; do
  case "$line" in
    "+++ b/"*) current="${line#+++ b/}"; continue ;;
    "+++"*|"---"*) continue ;;
    "+"*) ;;
    *) continue ;;
  esac
  text="${line#+}"
  if printf '%s' "$text" | grep -Eiq '(api[_-]?key|secret|token|password)[[:space:]]*[:=][[:space:]]*["'"'"']?[A-Za-z0-9_/+=-]{16,}'; then
    block "secret-assignment" "$current"
  fi
  if printf '%s' "$text" | grep -Eq 'BEGIN [A-Z ]*PRIVATE KEY'; then
    block "private-key-block" "$current"
  fi
  if printf '%s' "$text" | grep -Eq 'ipk_live_[A-Za-z0-9]+'; then
    block "live-payments-key" "$current"
  fi
  if printf '%s' "$text" | grep -Eio '[a-z0-9.-]+\.beyondigital\.in' | grep -Eivq '^auth\.beyondigital\.in$'; then
    block "internal-host" "$current"
  fi
  if printf '%s' "$text" | grep -Eiq '[A-Za-z0-9._%+-]+@beyondigital\.in'; then
    block "personal-address" "$current"
  fi
done < <(git diff --unified=0 "$base"...HEAD)

exit "$status"
