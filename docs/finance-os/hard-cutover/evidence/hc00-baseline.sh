#!/usr/bin/env bash
# HC00 baseline sequence — one cargo process at a time, CARGO_INCREMENTAL=0.
cd /home/ubuntu/repos/LedgerMind/apps/core || exit 1
export CARGO_INCREMENTAL=0

echo "=== BASELINE START $(date -u +%FT%TZ) ==="
echo "=== source SHA: $(git rev-parse HEAD) ==="
echo "=== rustc: $(rustc --version) / cargo: $(cargo --version) ==="
echo "=== docker: $(docker version --format '{{.Server.Version}}' 2>&1) ==="

echo "=== STEP 1: cargo test (default suite) $(date -u +%FT%TZ) ==="
cargo test --locked 2>&1
echo "=== STEP 1 exit: $? $(date -u +%FT%TZ) ==="

echo "=== STEP 2: cargo test tests-container (real Docker/PG) $(date -u +%FT%TZ) ==="
cargo test --manifest-path tests-container/Cargo.toml --locked 2>&1
echo "=== STEP 2 exit: $? $(date -u +%FT%TZ) ==="

echo "=== STEP 3: clippy core $(date -u +%FT%TZ) ==="
cargo clippy --all-targets --locked -- -D warnings 2>&1
echo "=== STEP 3 exit: $? $(date -u +%FT%TZ) ==="

echo "=== STEP 4: clippy tests-container $(date -u +%FT%TZ) ==="
cargo clippy --manifest-path tests-container/Cargo.toml --all-targets --locked -- -D warnings 2>&1
echo "=== STEP 4 exit: $? $(date -u +%FT%TZ) ==="

echo "=== BASELINE END $(date -u +%FT%TZ) ==="
