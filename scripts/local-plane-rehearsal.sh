#!/usr/bin/env bash
# HC10-F — local/embedded storage-plane rehearsal.
# Boots ledgermind-local on a fresh data dir (embedded PostgreSQL), then proves
# the hard-cutover contract cells: provision, canonical journey, worker drain,
# restart boundary, typed refusals. All assertions go through the public HTTP
# surface or read-only SQL on the embedded DB — no writes outside the API.
#
# Prereqs:
#   - cargo build --features local --bin ledgermind-local (repo: apps/core)
#   - python3 (JWT mint for second-tenant probe), curl, psql (optional; DB checks
#     are skipped if absent)
#   - The two local-boot fixes from patches/hc10f-local-boot-fixes.patch must be
#     applied (integration tip does not boot the local runtime without them).
#
# Usage: scripts/local-plane-rehearsal.sh [data-dir] [binary]
# Env:   PG_MIRROR=1 seeds <data>/pg/install from the Google Maven mirror when
#        repo1.maven.org rate-limits (429). Offline otherwise OK if
#        pg/install/<semver>/ already exists — setup() then skips all network.

set -euo pipefail

DATA_DIR="${1:-/tmp/hc10f-rehearsal/data}"
BIN="${2:-./target/debug/ledgermind-local}"
LOG_DIR="$(dirname "$DATA_DIR")"
SEED_TENANT="fc8bc404-a3ff-4cdb-bd19-1a752fe3fdad"   # fixed bootstrap seed id
PG_VER="18.6.0"
MAVEN_JAR="embedded-postgres-binaries-linux-amd64-${PG_VER}.jar"
MIRROR="https://maven-central.storage-download.googleapis.com/maven2/io/zonky/test/postgres/embedded-postgres-binaries-linux-amd64/${PG_VER}/${MAVEN_JAR}"

say() { printf '\n=== %s ===\n' "$*"; }

# --- 1. Seed embedded-PG binaries (Maven Central 429 workaround) -------------
# postgresql_embedded::setup() is network-free iff a dir named <semver> exists
# under <data>/pg/install. The Zonky txz inside the jar ships initdb/pg_ctl/
# postgres (no psql — a system client works for read checks).
if [ ! -d "$DATA_DIR/pg/install/$PG_VER" ]; then
    mkdir -p "$DATA_DIR/pg/install"
    say "seeding embedded postgres $PG_VER binaries"
    curl -fsSL "$MIRROR" -o "/tmp/$MAVEN_JAR"
    PG_VER="$PG_VER" python3 - "$DATA_DIR" "/tmp/$MAVEN_JAR" <<'PY'
import sys, zipfile, tarfile, io, os, shutil
data, jar = sys.argv[1], sys.argv[2]
ver = os.environ["PG_VER"]
install = os.path.join(data, "pg", "install")
tmp = os.path.join(install, ".extract-tmp")
shutil.rmtree(tmp, ignore_errors=True)
os.makedirs(tmp, exist_ok=True)
z = zipfile.ZipFile(jar)
txz = z.read("postgres-linux-x86_64.txz")
with tarfile.open(fileobj=io.BytesIO(txz), mode="r:xz") as t:
    t.extractall(tmp)
# the txz ships {pgsql|}/bin,lib,share — normalize to install/<ver>/{bin,...}
root = os.path.join(tmp, "pgsql")
src = root if os.path.isdir(root) else tmp
dst = os.path.join(install, ver)
shutil.rmtree(dst, ignore_errors=True)
os.rename(src, dst)
shutil.rmtree(tmp, ignore_errors=True)
print("seeded", dst)
PY
fi

# --- 2. First boot -----------------------------------------------------------
say "boot 1 (fresh dir)"
"$BIN" --data-dir "$DATA_DIR" --port 0 >"$LOG_DIR/boot1.log" 2>&1 &
BOOT_PID=$!
for i in $(seq 1 60); do
    [ -f "$DATA_DIR/server.json" ] && break; sleep 2
done
PORT=$(python3 -c "import json;print(json.load(open('$DATA_DIR/server.json'))['port'])")
ORIGIN="http://127.0.0.1:$PORT"
echo "serving at $ORIGIN (pid $(python3 -c "import json;print(json.load(open('$DATA_DIR/server.json'))['pid'])"))"
grep -E "local bootstrap complete|created=" "$LOG_DIR/boot1.log" | tail -2

say "session mint"
TOKEN=$(curl -fsS -X POST "$ORIGIN/api/v1/local/session" | python3 -c "import json,sys;print(json.load(sys.stdin)['token'])")
H=(-H "Authorization: Bearer $TOKEN" -H "x-tenant-id: $SEED_TENANT" -H "Content-Type: application/json")

# --- 3. Provision a second tenant via the public surface ---------------------
# POST /api/v2/finance/identity/provision-company — NOT a /commands/* op; the
# identity router mounts it directly (meta.rs). Returns the provisioning op row.
say "provision_company"
curl -fsS -X POST "$ORIGIN/api/v2/finance/identity/provision-company" \
  "${H[@]}" -d '{"idempotency_key":"hc10f-prov-1","payload":{"organization":{"kind":"new","name":"HC10F Rehearsal Co"},"entity_display_name":"HC10F Rehearsal Co","preferences":{"base_currency":"INR","country":"IN","fiscal_year_start_month":4,"business_type":"service"},"accounting_timezone":"Asia/Kolkata"}}' \
  | tee "$LOG_DIR/provision.json" | python3 -c "import json,sys;d=json.load(sys.stdin);o=d.get('data',d);print('state:',o.get('state'),'steps:',o.get('completed_steps'))"
NEW_TENANT=$(python3 -c "import json;d=json.load(open('$LOG_DIR/provision.json'));o=d.get('data',d);print(o['result_tenant_id'])" 2>/dev/null || true)
echo "new tenant: ${NEW_TENANT:-<see provision.json>}"

# --- 4. Journey smoke (exact money) ------------------------------------------
say "v1 journal post + trial-balance"
curl -fsS -X POST "$ORIGIN/api/v1/journal-entries" "${H[@]}" \
  -d '{"description":"rehearsal office supplies","value_date":"2026-10-05","lines":[{"account_number":"6500","account_name":"Office supplies","account_type":"EXPENSE","debit_amount":"2500.00","credit_amount":"0"},{"account_number":"1000","account_name":"Cash","account_type":"ASSET","debit_amount":"0","credit_amount":"2500.00"}]}'
curl -fsS "${H[@]:0:4}" "$ORIGIN/api/v1/reports/trial-balance" \
  | python3 -c "import json,sys;d=json.load(sys.stdin);print('debits:',d['total_debits'],'credits:',d['total_credits'],'balanced:',d['balanced'])"

say "v2 canonical write + idempotent replay"
for n in 1 2; do
  curl -fsS -X POST "$ORIGIN/api/v2/finance/commands/core.accounts.upsert" "${H[@]}" \
    -d '{"idempotency_key":"hc10f-acc-6600","payload":{"account_number":"6600","account_name":"Travel","account_type":"EXPENSE","is_active":true}}' \
    | python3 -c "import json,sys;d=json.load(sys.stdin);print('try$n replayed:',d.get('replayed'),'state:',d['receipt']['state'])"
done

say "banking stage -> worker-driven parse/commit"
BA=$(curl -fsS -X POST "$ORIGIN/api/v2/finance/commands/banking.account.open" "${H[@]}" \
  -d '{"idempotency_key":"hc10f-ba-1","payload":{"account_key":"SEED-001","display_name":"Seed Bank","institution":"HDFC","currency":"INR","external_ref_masked":"****4821","connector":"CSV","posting_role":"LEDGER"}}' \
  | python3 -c "import json,sys;print(json.load(sys.stdin)['receipt']['result']['bank_account_id'])")
IMP=$(python3 - <<PY
import json
print(json.dumps({"idempotency_key":"hc10f-imp-1","payload":{
 "bank_account_id":"$BA","source_kind":"CSV","source_name":"oct.csv",
 "content":[b for b in b"date,description,amount\n2026-10-01,Coffee,-150.00\n2026-10-02,Salary,2500.00\n"],
 "parser_name":"csv","parser_version":1,
 "mapping":{"encoding":"utf-8","delimiter":",","has_header":True,
  "date_format":"%Y-%m-%d","decimal_separator":".","thousands_separator":None,
  "columns":{"booking_date":"date","description":"description","amount":"amount"},
  "amount_mode":"SIGNED","sign_rule":{"negative_is_debit":True},
  "currency_default":"INR","timezone":"Asia/Kolkata"}}}))
PY
)
IMP_ID=$(curl -fsS -X POST "$ORIGIN/api/v2/finance/commands/banking.import.stage" "${H[@]}" -d "$IMP" \
  | python3 -c "import json,sys;print(json.load(sys.stdin)['receipt']['result']['import_id'])")
for i in 1 2 3 4 5 6; do sleep 3
  ST=$(curl -fsS "${H[@]:0:4}" "$ORIGIN/api/v2/finance/reads/banking/get_import?import_id=$IMP_ID" | python3 -c "import json,sys;print(json.load(sys.stdin)['data']['status'])")
  echo "poll $i: $ST"; [ "$ST" = "COMMITTED" ] && break
done

# --- 5. Worker proof ----------------------------------------------------------
say "worker heartbeat + job row (read-only psql if available)"
PGPORT=$(grep -oE 'port=[0-9]+' "$LOG_DIR/boot1.log" | head -1 | cut -d= -f2 || true)
PGPASS=$(python3 -c "import json;print(json.load(open('$DATA_DIR/pg-credentials.json'))['password'])" 2>/dev/null || true)
if [ -n "${PGPORT:-}" ] && [ -n "${PGPASS:-}" ] && command -v psql >/dev/null; then
  PGPASSWORD="$PGPASS" psql -h 127.0.0.1 -p "$PGPORT" -U postgres -d tenant_pool \
    -c "SET search_path TO tenant_bootstrap_seed; SELECT worker_id,state,pass_count FROM worker_heartbeats;" \
    -c "SET search_path TO tenant_bootstrap_seed; SELECT handler,state,result FROM jobs;"
fi

# --- 6. Restart boundary ------------------------------------------------------
say "kill -9 + restart"
SRV_PID=$(python3 -c "import json;print(json.load(open('$DATA_DIR/server.json'))['pid'])")
kill -9 "$SRV_PID" || true
rm -f "$DATA_DIR/server.json"
sleep 2
# NOTE: the orphaned embedded postgres may still hold the data-dir lock; the
# first restart's pg_ctl probe triggers its shutdown, so retry once.
"$BIN" --data-dir "$DATA_DIR" --port 0 >"$LOG_DIR/boot2-restart.log" 2>&1 &
sleep 10
if [ ! -f "$DATA_DIR/server.json" ]; then
    echo "first restart attempt failed (orphaned postmaster lock) — retrying"
    "$BIN" --data-dir "$DATA_DIR" --port 0 >>"$LOG_DIR/boot2-restart.log" 2>&1 &
    sleep 15
fi
PORT=$(python3 -c "import json;print(json.load(open('$DATA_DIR/server.json'))['port'])")
ORIGIN="http://127.0.0.1:$PORT"
grep -E "created=" "$LOG_DIR/boot2-restart.log" | tail -1
TOKEN=$(curl -fsS -X POST "$ORIGIN/api/v1/local/session" | python3 -c "import json,sys;print(json.load(sys.stdin)['token'])")
curl -fsS -H "Authorization: Bearer $TOKEN" -H "x-tenant-id: $SEED_TENANT" \
  "$ORIGIN/api/v1/reports/trial-balance" \
  | python3 -c "import json,sys;d=json.load(sys.stdin);print('post-restart debits:',d['total_debits'],'balanced:',d['balanced'])"

# --- 7. Typed refusals --------------------------------------------------------
say "refusal probes"
curl -sS -X POST "$ORIGIN/auth/workspaces" -H "Authorization: Bearer $TOKEN" \
  -H "x-tenant-id: $SEED_TENANT" -H "Content-Type: application/json" \
  -d '{"name":"Second WS","preferences":{"base_currency":"USD","country":"US","fiscal_year_start_month":1,"business_type":"service"}}'
echo
curl -sS -X POST "$ORIGIN/api/v2/finance/commands/migration.open" \
  -H "Authorization: Bearer $TOKEN" -H "x-tenant-id: $SEED_TENANT" -H "Content-Type: application/json" \
  -d '{"idempotency_key":"hc10f-mig","payload":{"migration_key":"probe","batch_size":500}}'
echo
curl -sS -H "Authorization: Bearer $TOKEN" -H "x-tenant-id: 00000000-0000-0000-0000-000000000099" \
  "$ORIGIN/api/v1/accounts"
echo
say "done — teardown"
pkill -f "ledgermind-local.*$DATA_DIR" || true
