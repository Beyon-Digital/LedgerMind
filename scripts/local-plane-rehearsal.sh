#!/usr/bin/env bash
# HC10-F + HC10-H — local/embedded storage-plane rehearsal.
# Boots ledgermind-local on a fresh data dir (embedded PostgreSQL), then proves
# the hard-cutover contract cells: provision, canonical journey, worker drain —
# including HC10-H's two fixed cells:
#   F-1  the local worker drains EVERY provisioned tenant, not just the boot
#        seed (membership fan-out + periodic sync in embedded.rs);
#   F-2  first boot after kill -9 succeeds — the orphan postmaster is reaped
#        and a stale postmaster.pid is removed, never a live lock.
# All assertions go through the public HTTP surface or read-only SQL on the
# embedded DB — no writes outside the API.
#
# Prereqs:
#   - cargo build --features local --bin ledgermind-local (repo: apps/core)
#   - python3 (JWT mint for second-tenant probe), curl, psql (optional; DB checks
#     are skipped if absent)
#
# Usage: scripts/local-plane-rehearsal.sh [data-dir] [binary]
# Env:   PG_MIRROR=1 seeds <data>/pg/install from the Google Maven mirror when
#        repo1.maven.org rate-limits (429). Offline otherwise OK if
#        pg/install/<semver>/ already exists — setup() then skips all network.

set -euo pipefail

DATA_DIR="${1:-/tmp/hc10h-rehearsal/data}"
BIN="${2:-./target/debug/ledgermind-local}"
LOG_DIR="$(dirname "$DATA_DIR")"
# The rehearsal forges extra-tenant tokens, so it pins the signing key the
# runtime would otherwise make per boot and never write down.
export JWT_SIGNING_SECRET="${JWT_SIGNING_SECRET:-$(python3 -c 'import secrets;print(secrets.token_hex(32))')}"
SEED_TENANT=""   # bootstrap seed id — random v4 per data dir, derived post-mint
SEED_SCHEMA="tenant_bootstrap_seed"
LOCAL_USER="11111111-1111-1111-1111-111111111111"
PG_VER="18.6.0"
MAVEN_JAR="embedded-postgres-binaries-linux-amd64-${PG_VER}.jar"
MIRROR="https://maven-central.storage-download.googleapis.com/maven2/io/zonky/test/postgres/embedded-postgres-binaries-linux-amd64/${PG_VER}/${MAVEN_JAR}"

say() { printf '\n=== %s ===\n' "$*"; }

# Wait for server.json written by pid $1 (stale crash files name a dead pid —
# never accepted). $2 = timeout seconds.
wait_serving() {
    local want="$1" limit="${2:-90}" i
    for i in $(seq 1 "$limit"); do
        if [ -f "$DATA_DIR/server.json" ]; then
            local p
            p=$(python3 -c "import json;print(json.load(open('$DATA_DIR/server.json')).get('pid',0))" 2>/dev/null || true)
            [ "$p" = "$want" ] && return 0
        fi
        kill -0 "$want" 2>/dev/null || { echo "server pid $want exited early"; return 1; }
        sleep 1
    done
    echo "server.json for pid $want never appeared"
    return 1
}

mint_token() { # $1 = extra tenant_id, $2 = extra schema_name (optional)
    python3 - "$DATA_DIR" "$SEED_TENANT" "$SEED_SCHEMA" "$LOCAL_USER" "${1:-}" "${2:-}" <<'PY'
import json, sys, time, hmac, hashlib, base64
data_dir, seed_t, seed_s, user, extra_t, extra_s = sys.argv[1:7]
import os
secret = os.environ["JWT_SIGNING_SECRET"]
scopes = ["ledger:read","ledger:write","tax:read","tax:write","media:read",
          "media:write","copilot:write","invoice:approve","workspace:read","workspace:write"]
maps = [{"tenant_id": seed_t, "schema_name": seed_s, "scopes": scopes}]
if extra_t:
    maps.append({"tenant_id": extra_t, "schema_name": extra_s, "scopes": scopes})
claims = {"sub": user, "iat": int(time.time()), "exp": int(time.time())+43200,
          "active_tenant_context": seed_t, "tenant_mappings": maps}
def b64(b): return base64.urlsafe_b64encode(b).rstrip(b'=')
h = b64(json.dumps({"alg":"HS256","typ":"JWT"},separators=(',',':')).encode())
p = b64(json.dumps(claims,separators=(',',':')).encode())
s = b64(hmac.new(secret.encode(), h+b'.'+p, hashlib.sha256).digest())
print((h+b'.'+p+b'.'+s).decode())
PY
}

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
wait_serving "$BOOT_PID" 120
PORT=$(python3 -c "import json;print(json.load(open('$DATA_DIR/server.json'))['port'])")
ORIGIN="http://127.0.0.1:$PORT"
echo "serving at $ORIGIN (pid $BOOT_PID)"
grep -E "local bootstrap complete|created=" "$LOG_DIR/boot1.log" | tail -2

say "session mint"
TOKEN=$(curl -fsS -X POST -H "x-ledgermind-launch: $(cat "$DATA_DIR/launch-secret")" "$ORIGIN/api/v1/local/session" | python3 -c "import json,sys;print(json.load(sys.stdin)['token'])")
# The seed tenant id is generated per data dir (v4) — recover it (and the
# schema) from the minted claims rather than hardcoding yesterday's run.
SEED_TENANT=$(python3 -c "import json,base64;p='$TOKEN'.split('.')[1];p+='='*(-len(p)%4);print(json.loads(base64.urlsafe_b64decode(p))['active_tenant_context'])")
SEED_SCHEMA=$(python3 -c "import json,base64;p='$TOKEN'.split('.')[1];p+='='*(-len(p)%4);print(json.loads(base64.urlsafe_b64decode(p))['tenant_mappings'][0]['schema_name'])")
echo "seed tenant: $SEED_TENANT schema: $SEED_SCHEMA"
H=(-H "Authorization: Bearer $TOKEN" -H "x-tenant-id: $SEED_TENANT" -H "Content-Type: application/json")

# --- 3. Provision a second tenant via the public surface ---------------------
# POST /api/v2/finance/identity/provision-company — NOT a /commands/* op; the
# identity router mounts it directly (meta.rs). Returns the provisioning op row.
say "provision_company"
curl -fsS -X POST "$ORIGIN/api/v2/finance/identity/provision-company" \
  "${H[@]}" -d '{"idempotency_key":"hc10h-prov-1","payload":{"organization":{"kind":"new","name":"HC10H Rehearsal Co"},"entity_display_name":"HC10H Rehearsal Co","preferences":{"base_currency":"INR","country":"IN","fiscal_year_start_month":4,"business_type":"service"},"accounting_timezone":"Asia/Kolkata"}}' \
  | tee "$LOG_DIR/provision.json" | python3 -c "import json,sys;d=json.load(sys.stdin);o=d.get('data',d);print('state:',o.get('state'),'steps:',o.get('completed_steps'))"
NEW_TENANT=$(python3 -c "import json;d=json.load(open('$LOG_DIR/provision.json'));o=d.get('data',d);print(o['result_tenant_id'])" 2>/dev/null || true)
NEW_SCHEMA="tenant_$(echo "${NEW_TENANT:-0}" | tr -d '-')"
echo "new tenant: ${NEW_TENANT:-<see provision.json>} schema: $NEW_SCHEMA"

# --- 4. Journey smoke (exact money) ------------------------------------------
say "v2 journal.post + control tie-out"
# v2 is the only writer: chart accounts must exist before posting.
curl -fsS -X POST "$ORIGIN/api/v2/finance/commands/core.accounts.upsert" "${H[@]}" \
  -d '{"idempotency_key":"hc10h-acc-6500","payload":{"account_number":"6500","account_name":"Office supplies","account_type":"EXPENSE","is_active":true}}' > /dev/null
curl -fsS -X POST "$ORIGIN/api/v2/finance/commands/core.accounts.upsert" "${H[@]}" \
  -d '{"idempotency_key":"hc10h-acc-1000","payload":{"account_number":"1000","account_name":"Cash","account_type":"ASSET","is_active":true}}' > /dev/null
curl -fsS -X POST "$ORIGIN/api/v2/finance/commands/journal.post" "${H[@]}" \
  -d '{"idempotency_key":"hc10h-journal-1","payload":{"accounting_date":"2026-10-05","description":"rehearsal office supplies","lines":[{"account_number":"6500","debit":"2500.0000","credit":"0.0000"},{"account_number":"1000","debit":"0.0000","credit":"2500.0000"}]}}' \
  | tee "$LOG_DIR/journal.json" | python3 -c "import json,sys;d=json.load(sys.stdin);print('journal state:',d['receipt']['state'])"
BOOK_ID=$(curl -fsS -G "$ORIGIN/api/v2/finance/reads/core/books" "${H[@]:0:4}" \
  | python3 -c "import json,sys;d=json.load(sys.stdin);items=(d.get('data',{}) or {}).get('items') or [];print(items[0]['id'])")
curl -fsS -G "$ORIGIN/api/v2/finance/reads/reporting/control_tie_out" "${H[@]:0:4}" \
  --data-urlencode 'spec={"as_of":"2026-10-05","limit":100}' \
  | python3 -c "import json,sys;d=json.load(sys.stdin);rows=d.get('data',{}).get('rows') or [];bad=[r for r in rows if r.get('difference')!='0.0000'];print('tie-out rows:',len(rows),'nonzero-diff:',len(bad));sys.exit(1 if bad else 0)"

say "v2 canonical write + idempotent replay"
for n in 1 2; do
  curl -fsS -X POST "$ORIGIN/api/v2/finance/commands/core.accounts.upsert" "${H[@]}" \
    -d '{"idempotency_key":"hc10h-acc-6600","payload":{"account_number":"6600","account_name":"Travel","account_type":"EXPENSE","is_active":true}}' \
    | python3 -c "import json,sys;d=json.load(sys.stdin);print('try$n replayed:',d.get('replayed'),'state:',d['receipt']['state'])"
done

say "banking stage -> worker-driven parse/commit (seed tenant)"
BA=$(curl -fsS -X POST "$ORIGIN/api/v2/finance/commands/banking.account.open" "${H[@]}" \
  -d '{"idempotency_key":"hc10h-ba-1","payload":{"account_key":"SEED-001","display_name":"Seed Bank","institution":"HDFC","currency":"INR","external_ref_masked":"****4821","connector":"CSV","posting_role":"LEDGER"}}' \
  | python3 -c "import json,sys;print(json.load(sys.stdin)['receipt']['result']['bank_account_id'])")
IMP=$(python3 - "$BA" <<'PY'
import json, sys
ba = sys.argv[1]
print(json.dumps({"idempotency_key":"hc10h-imp-1","payload":{
 "bank_account_id":ba,"source_kind":"CSV","source_name":"oct.csv",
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
for i in $(seq 1 10); do sleep 3
  ST=$(curl -fsS "${H[@]:0:4}" "$ORIGIN/api/v2/finance/reads/banking/get_import?import_id=$IMP_ID" | python3 -c "import json,sys;print(json.load(sys.stdin)['data']['status'])")
  echo "poll $i: $ST"; [ "$ST" = "COMMITTED" ] && break
done
[ "$ST" = "COMMITTED" ] || { echo "SEED import never committed"; exit 1; }

# --- 4b. F-1 — provisioned tenant drains (HC10-H fix proof) -------------------
# Pre-fix this cell stayed QUEUED forever: the worker SP only had a membership
# on the boot-seed entity. Post-fix the membership fan-out + scope refresh
# pick the provisioned tenant up within seconds.
say "F-1: banking stage on the PROVISIONED tenant drains"
T2=$(mint_token "$NEW_TENANT" "$NEW_SCHEMA")
H2=(-H "Authorization: Bearer $T2" -H "x-tenant-id: $NEW_TENANT" -H "Content-Type: application/json")
BA2=$(curl -fsS -X POST "$ORIGIN/api/v2/finance/commands/banking.account.open" "${H2[@]}" \
  -d '{"idempotency_key":"hc10h-ba-2","payload":{"account_key":"PROV-001","display_name":"Provisioned Bank","institution":"ICICI","currency":"INR","external_ref_masked":"****9021","connector":"CSV","posting_role":"LEDGER"}}' \
  | python3 -c "import json,sys;print(json.load(sys.stdin)['receipt']['result']['bank_account_id'])")
IMP2=$(python3 - "$BA2" <<'PY'
import json, sys
ba = sys.argv[1]
print(json.dumps({"idempotency_key":"hc10h-imp-2","payload":{
 "bank_account_id":ba,"source_kind":"CSV","source_name":"prov.csv",
 "content":[b for b in b"date,description,amount\n2026-10-03,Vendor bill,-1200.00\n2026-10-04,Receipt,3400.00\n"],
 "parser_name":"csv","parser_version":1,
 "mapping":{"encoding":"utf-8","delimiter":",","has_header":True,
  "date_format":"%Y-%m-%d","decimal_separator":".","thousands_separator":None,
  "columns":{"booking_date":"date","description":"description","amount":"amount"},
  "amount_mode":"SIGNED","sign_rule":{"negative_is_debit":True},
  "currency_default":"INR","timezone":"Asia/Kolkata"}}}))
PY
)
IMP2_ID=$(curl -fsS -X POST "$ORIGIN/api/v2/finance/commands/banking.import.stage" "${H2[@]}" -d "$IMP2" \
  | python3 -c "import json,sys;print(json.load(sys.stdin)['receipt']['result']['import_id'])")
ST2=""
for i in $(seq 1 20); do sleep 3
  ST2=$(curl -fsS "${H2[@]:0:4}" "$ORIGIN/api/v2/finance/reads/banking/get_import?import_id=$IMP2_ID" | python3 -c "import json,sys;print(json.load(sys.stdin)['data']['status'])")
  echo "prov-tenant poll $i: $ST2"; [ "$ST2" = "COMMITTED" ] && break
done
[ "$ST2" = "COMMITTED" ] || { echo "F-1 FAILED: provisioned-tenant import never committed"; exit 1; }
echo "F-1 PASSED: provisioned tenant drained to COMMITTED"

# --- 5. Worker proof ----------------------------------------------------------
say "worker heartbeat + job rows (read-only psql if available)"
PGPORT=$(grep -oE 'port=[0-9]+' "$LOG_DIR/boot1.log" | head -1 | cut -d= -f2 || true)
PGPASS=$(python3 -c "import json;print(json.load(open('$DATA_DIR/pg-credentials.json'))['password'])" 2>/dev/null || true)
if [ -n "${PGPORT:-}" ] && [ -n "${PGPASS:-}" ] && command -v psql >/dev/null; then
  PGPASSWORD="$PGPASS" psql -h 127.0.0.1 -p "$PGPORT" -U postgres -d tenant_pool \
    -c "SET search_path TO $SEED_SCHEMA; SELECT worker_id,state,pass_count,diag FROM worker_heartbeats;" \
    -c "SET search_path TO $SEED_SCHEMA; SELECT handler,state FROM jobs;" \
    -c "SET search_path TO \"$NEW_SCHEMA\"; SELECT worker_id,state,pass_count,diag FROM worker_heartbeats;" \
    -c "SET search_path TO \"$NEW_SCHEMA\"; SELECT handler,state FROM jobs;" 2>/dev/null || true
  PGPASSWORD="$PGPASS" psql -h 127.0.0.1 -p "$PGPORT" -U postgres -d global_catalog \
    -c "SELECT entity_id::text, role::text, status::text FROM entity_memberships WHERE service_principal_id IS NOT NULL;"
fi

# --- 6. F-2 — restart boundary, single-attempt (HC10-H fix proof) -------------
say "F-2a: second live boot on the same dir is refused"
if timeout 60 "$BIN" --data-dir "$DATA_DIR" --port 0 >"$LOG_DIR/double-boot.log" 2>&1; then
    echo "F-2a FAILED: second boot did not refuse"; exit 1
fi
grep -E "already owns" "$LOG_DIR/double-boot.log" && echo "F-2a PASSED: live owner refused"

say "F-2b: kill -9 server (postmaster orphaned) -> immediate next boot succeeds"
SRV_PID=$(python3 -c "import json;print(json.load(open('$DATA_DIR/server.json'))['pid'])")
kill -9 "$SRV_PID" || true
sleep 2
pgrep -f "postgres.*$DATA_DIR" >/dev/null && echo "orphan postmaster alive after kill -9 (expected)"
"$BIN" --data-dir "$DATA_DIR" --port 0 >"$LOG_DIR/boot2-restart.log" 2>&1 &
BOOT2_PID=$!
wait_serving "$BOOT2_PID" 120   # single attempt — no retry
# tracing writes ANSI escapes — strip before grepping key=value tokens.
sed -e 's/\x1b\[[0-9;]*m//g' "$LOG_DIR/boot2-restart.log" | grep -E "created=" | tail -1
grep -E "orphaned postmaster|stale postmaster" "$LOG_DIR/boot2-restart.log" || true
PORT=$(python3 -c "import json;print(json.load(open('$DATA_DIR/server.json'))['port'])")
ORIGIN="http://127.0.0.1:$PORT"
TOKEN=$(curl -fsS -X POST -H "x-ledgermind-launch: $(cat "$DATA_DIR/launch-secret")" "$ORIGIN/api/v1/local/session" | python3 -c "import json,sys;print(json.load(sys.stdin)['token'])")
curl -fsS -G -H "Authorization: Bearer $TOKEN" -H "x-tenant-id: $SEED_TENANT" \
  "$ORIGIN/api/v2/finance/reads/core/journals" --data-urlencode "book_id=$BOOK_ID" \
  | python3 -c "import json,sys;d=json.load(sys.stdin);items=(d.get('data',{}) or {}).get('items') or [];print('post-restart journals:',len(items));sys.exit(0 if items else 1)"
sed -e 's/\x1b\[[0-9;]*m//g' "$LOG_DIR/boot2-restart.log" | grep -q "created=false" && echo "F-2b PASSED: first boot after kill -9 succeeded with data intact" || { echo "F-2b FAILED"; exit 1; }

say "F-2c: SIGKILL the postmaster + server -> stale postmaster.pid removed, boot succeeds"
PG_PID=$(head -1 "$DATA_DIR/pg/data/postmaster.pid" | tr -d ' ' || true)
SRV_PID=$(python3 -c "import json;print(json.load(open('$DATA_DIR/server.json'))['pid'])")
[ -n "${PG_PID:-}" ] && kill -9 "$PG_PID" || true
kill -9 "$SRV_PID" || true
sleep 2
"$BIN" --data-dir "$DATA_DIR" --port 0 >"$LOG_DIR/boot3-restart.log" 2>&1 &
BOOT3_PID=$!
wait_serving "$BOOT3_PID" 120
sed -e 's/\x1b\[[0-9;]*m//g' "$LOG_DIR/boot3-restart.log" | grep -E "created=" | tail -1
PORT=$(python3 -c "import json;print(json.load(open('$DATA_DIR/server.json'))['port'])")
ORIGIN="http://127.0.0.1:$PORT"
TOKEN=$(curl -fsS -X POST -H "x-ledgermind-launch: $(cat "$DATA_DIR/launch-secret")" "$ORIGIN/api/v1/local/session" | python3 -c "import json,sys;print(json.load(sys.stdin)['token'])")
curl -fsS -G -H "Authorization: Bearer $TOKEN" -H "x-tenant-id: $SEED_TENANT" \
  "$ORIGIN/api/v2/finance/reads/core/journals" --data-urlencode "book_id=$BOOK_ID" \
  | python3 -c "import json,sys;d=json.load(sys.stdin);items=(d.get('data',{}) or {}).get('items') or [];print('post-crash journals:',len(items));sys.exit(0 if items else 1)"
sed -e 's/\x1b\[[0-9;]*m//g' "$LOG_DIR/boot3-restart.log" | grep -q "created=false" && echo "F-2c PASSED: first boot after postmaster SIGKILL succeeded (crash recovery)" || { echo "F-2c FAILED"; exit 1; }

# --- 7. Typed refusals --------------------------------------------------------
say "refusal probes"
curl -sS -X POST "$ORIGIN/auth/workspaces" -H "Authorization: Bearer $TOKEN" \
  -H "x-tenant-id: $SEED_TENANT" -H "Content-Type: application/json" \
  -d '{"name":"Second WS","preferences":{"base_currency":"USD","country":"US","fiscal_year_start_month":1,"business_type":"service"}}'
echo
curl -sS -X POST "$ORIGIN/api/v2/finance/commands/migration.open" \
  -H "Authorization: Bearer $TOKEN" -H "x-tenant-id: $SEED_TENANT" -H "Content-Type: application/json" \
  -d '{"idempotency_key":"hc10h-mig","payload":{"migration_key":"probe","batch_size":500}}'
echo
curl -sS -H "Authorization: Bearer $TOKEN" -H "x-tenant-id: 00000000-0000-0000-0000-000000000099" \
  "$ORIGIN/api/v2/finance/reads/core/books"
echo
say "done — teardown"
pkill -f "ledgermind-local.*$DATA_DIR" || true
