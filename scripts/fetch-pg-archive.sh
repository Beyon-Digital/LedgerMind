#!/usr/bin/env bash
# Prefetch the pinned PostgreSQL archive into the postgresql_embedded
# "bundled" build cache (~/.theseus/postgresql/) so `cargo build` embeds it
# without touching the network.
#
# Why this exists: postgresql_embedded's build-dep on postgresql_archive is
# `default-features = false` with no tls-* feature, so the build script's
# reqwest has NO TLS backend and every api.github.com request dies at
# connect (observed in CI as "Request failed after 3 retries" on all four
# platforms). Resolver v2 does not unify build-dep features with normal-dep
# features, so we cannot fix TLS from our Cargo.toml. The build script's own
# offline path is the lever: when POSTGRESQL_VERSION is an exact `=x.y.z`
# req AND ~/.theseus/postgresql/postgresql-{version}-{target}.tar.gz exists,
# it reads the file instead of the releases API. prepare-desktop.sh exports
# POSTGRESQL_VERSION and calls this before `cargo build`.
set -euo pipefail

PG_VERSION="${POSTGRESQL_VERSION:-=18.6.0}"
# Hashes below belong to one exact release. A caret/range or a different
# version must never silently pair with the 18.6.0 checksums/cache.
if [[ "$PG_VERSION" != '=18.6.0' ]]; then
  echo "unsupported POSTGRESQL_VERSION '$PG_VERSION': the desktop archive and checksums are pinned to =18.6.0" >&2
  exit 1
fi
PG_VERSION="${PG_VERSION#=}"
BASE="https://github.com/theseus-rs/postgresql-binaries/releases/download/${PG_VERSION}"
TRIPLE="${CARGO_BUILD_TARGET:-$(rustc --print host-tuple)}"
# postgresql_embedded uses USERPROFILE on Windows, which need not be the
# same directory as Git Bash's HOME. Seed the cache Rust actually reads.
if [[ ( "$OSTYPE" == msys* || "$OSTYPE" == cygwin* ) && -n "${USERPROFILE:-}" ]]; then
  CACHE="$(cygpath -u "$USERPROFILE")/.theseus/postgresql"
else
  CACHE="$HOME/.theseus/postgresql"
fi
ARCHIVE="$CACHE/postgresql-${PG_VERSION}-${TRIPLE}.tar.gz"

# Pinned sha256 per target (from the release's published .sha256 assets) so a
# corrupted or tampered mirror fails loudly. bash 3.2 has no assoc arrays.
expected_sha() {
  case "$1" in
    x86_64-unknown-linux-gnu) printf '%s' bb3d09f876b2383e25a8c9ce09e32d185a03656a23d074f5195542b1b1b3ca61 ;;
    aarch64-apple-darwin)     printf '%s' a257bcdb8aa3301a13d6a5bcec48f8c9517045b7cbae71e50788b2615539e95b ;;
    x86_64-apple-darwin)      printf '%s' f8918fbe747e0d79bda58ad8f8afcf23ac384b847ff3af18856f0825ba54b031 ;;
    x86_64-pc-windows-msvc)   printf '%s' 7da44c2dbcda3b49688ea08ce8cf99cfe677adf565f53a9145bf9002c74db7d5 ;;
    *)
      echo "no pinned sha256 for target $1 — fetch ${BASE}/postgresql-${PG_VERSION}-$1.tar.gz.sha256 and add it" >&2
      return 1
      ;;
  esac
}

sha256check() {
  # macOS ships shasum but not sha256sum.
  if command -v sha256sum >/dev/null 2>&1; then
    echo "$1  $2" | sha256sum -c - >/dev/null 2>&1
  else
    echo "$1  $2" | shasum -a 256 -c - >/dev/null 2>&1
  fi
}

EXPECTED="$(expected_sha "$TRIPLE")"
mkdir -p "$CACHE"
if [[ -f "$ARCHIVE" ]]; then
  if sha256check "$EXPECTED" "$ARCHIVE"; then
    echo "ok   $ARCHIVE (already present, sha256 verified)"
    exit 0
  fi
  echo "bad  $ARCHIVE exists but sha256 mismatch — refetching"
  rm -f "$ARCHIVE"
fi

echo "get  $BASE/postgresql-${PG_VERSION}-${TRIPLE}.tar.gz -> $ARCHIVE"
trap 'rm -f "$ARCHIVE.tmp"' EXIT
curl -fsSL --retry 3 --retry-all-errors --connect-timeout 20 --max-time 600 \
  -o "$ARCHIVE.tmp" "$BASE/postgresql-${PG_VERSION}-${TRIPLE}.tar.gz"
if ! sha256check "$EXPECTED" "$ARCHIVE.tmp"; then
  echo "checksum mismatch for PostgreSQL $PG_VERSION ($TRIPLE)" >&2
  exit 1
fi
mv "$ARCHIVE.tmp" "$ARCHIVE"
echo "done — local-bundled builds will embed postgresql-${PG_VERSION}-${TRIPLE}"
