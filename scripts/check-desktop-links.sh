#!/usr/bin/env bash
# Refuse a bundled program that needs a library the person's computer may not
# have. A build machine has plenty (Homebrew's, or development packages), so a
# program can link to one and pass every test there, and start nowhere else.
#
#   scripts/check-desktop-links.sh <program>...
set -euo pipefail

(($# > 0)) || { echo "name at least one program" >&2; exit 1; }
failed=0
for program in "$@"; do
  test -s "$program" || { echo "missing program: $program" >&2; exit 1; }
  case "$(uname -s)" in
    Darwin)
      needed="$(otool -L "$program" | tail -n +2 | awk '{print $1}')"
      # Part of macOS itself, or carried inside the app.
      allowed='^(/usr/lib/|/System/Library/|@(rpath|executable_path|loader_path)/)'
      ;;
    Linux)
      needed="$(readelf -d "$program" | sed -n 's/.*(NEEDED).*\[\(.*\)\]/\1/p')"
      # The C and C++ runtimes, and OpenSSL, which the packages declare.
      allowed='^(ld-linux.*|lib(c|m|dl|rt|pthread|gcc_s|stdc\+\+|ssl|crypto)\.so(\..*)?)$'
      ;;
    # Windows installers carry the VC runtime, and MSVC builds have no
    # package manager's libraries to pick up.
    *) continue ;;
  esac
  other="$(grep -vE "$allowed" <<< "$needed" | grep . || true)"
  if [[ -n "$other" ]]; then
    echo "$program needs libraries that are not part of the system or the app:" >&2
    echo "$other" >&2
    failed=1
  fi
done
exit "$failed"
