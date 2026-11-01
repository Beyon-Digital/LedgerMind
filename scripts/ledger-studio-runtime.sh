#!/usr/bin/env bash
# Isolated cloud E2E runtime; these databases contain synthetic fixtures only.
set -euo pipefail
cd "$(dirname "$0")/.."
export GLOBAL_CATALOG_HOST=127.0.0.1 GLOBAL_CATALOG_PORT=55432
export GLOBAL_CATALOG_DB=ledger_studio_catalog GLOBAL_CATALOG_USER=postgres GLOBAL_CATALOG_PASSWORD=unused-local-trust
export TENANT_POOL_HOST=127.0.0.1 TENANT_POOL_PORT=55432
export TENANT_POOL_DB=ledger_studio_tenants TENANT_POOL_USER=postgres TENANT_POOL_PASSWORD=unused-local-trust
export REDIS_URL=redis://127.0.0.1:56379
export MEDIA_STORAGE_BACKEND=local MEDIA_STORAGE_ROOT=/workspace/.ledgermind-studio/media
export CORE_DEV_AUTH=1 CORE_CORS_ORIGINS=http://localhost:3000,http://127.0.0.1:3000
export COPILOT_LM_PROVIDER=hosted LEDGERMIND_CLOUD_LM_BASE_URL=http://127.0.0.1:18081/v1
export LEDGERMIND_CLOUD_MODEL=synthetic-e2e LEDGERMIND_CLOUD_TOKEN=synthetic-unused
unset AUTH_SERVICE_ISSUER_URL AUTH_SERVICE_AUDIENCE AUTH_SERVICE_JWKS_URL LEDGERMIND_CLOUD_TOKEN_FILE
case "${1:-core}" in
  core|core-canonical)
    if [ "${1:-core}" = core-canonical ]; then
      # Both the scripted fixture and actual isolated Py-mono use loopback.
      studio_test_issuer="${2:-http://127.0.0.1:18082}"
      studio_test_resource="${3:-ledger-studio-test}"
      python3 - "$studio_test_issuer" <<'PY'
import sys
from urllib.parse import urlsplit
origin = urlsplit(sys.argv[1])
if (origin.scheme != 'http' or origin.hostname not in ('127.0.0.1', 'localhost')
        or origin.username or origin.password or origin.query or origin.fragment
        or origin.path not in ('', '/')):
    raise SystemExit('Only a bare loopback test issuer is allowed')
PY
      export AUTH_SERVICE_ISSUER_URL="${studio_test_issuer%/}"
      export AUTH_SERVICE_AUDIENCE="$studio_test_resource"
      export AUTH_SERVICE_JWKS_URL="${studio_test_issuer%/}/.well-known/jwks.json"
    fi
    # Ephemeral signing material stays in process memory; never print it.
    export JWT_SIGNING_SECRET="$(python3 -c 'import secrets; print(secrets.token_hex(32))')"
    exec ./target/debug/core
    ;;
  worker)
    export FINANCE_WORKER_PRINCIPAL_ID="${2:?registered synthetic principal UUID required}"
    export FINANCE_WORKER_TENANTS="${3:?synthetic tenant UUID required}"
    export FINANCE_WORKER_ID="studio-e2e-${FINANCE_WORKER_PRINCIPAL_ID}"
    shift 3
    exec ./target/debug/core-worker "$@"
    ;;
  *) echo 'Use core, core-canonical, or worker PRINCIPAL_UUID TENANT_UUID' >&2; exit 2 ;;
esac
