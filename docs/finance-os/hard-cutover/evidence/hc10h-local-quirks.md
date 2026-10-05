# HC10-H evidence — local-runtime findings F-1 + F-2 fixed and re-verified

Lane: `finance-os-hard-cutover/hc10h-local-quirks` off
`finance-os-hard-cutover/integration` (tip `f37436f`). Follow-up to
`hc10-local-plane.md` findings F-1 (worker drains boot-seed entity only) and
F-2 (first boot after `kill -9` fails on an orphaned postmaster). Both are
fixed in `apps/core/src/local/embedded.rs` — **zero `finance/jobs/` edits;
the hosted multi-tenant worker's scope is untouched** — and re-proven by the
extended `scripts/local-plane-rehearsal.sh` on real boots.

## Root cause → fix

**F-1 — drain scope.** `local_worker_principal` registered the `local-worker`
service principal with a membership on the seed entity only, and
`entities_for_principal` (the worker's whole claim scope) is driven solely by
`entity_memberships` rows → `tenant_scopes` covered the seed; a job staged on
a tenant provisioned later stayed `QUEUED` forever. Fix (LOCAL-only):
`sync_local_worker_memberships` — one idempotent
`INSERT … SELECT … WHERE NOT EXISTS` granting the SP `DATA_ENTRY` membership
on every `status='ACTIVE'` entity in the local directory — runs once inside
`local_worker_principal` and every 2s in a reconciler task spawned by
`run_server`, so a company provisioned mid-session drains without restart.
Local `HostConfig.tenant_refresh_ms` 60_000→5_000 (config populated in
`embedded.rs`; no jobs-module edit — flagging the knob change per protocol).
`resolve_worker`'s per-row ACTIVE-membership check makes each fanned-out
entity claimable; lane dispatch is unchanged.

**F-2 — orphan postmaster.** SIGKILL strands the embedded postmaster holding
`pg/data/postmaster.pid`; `postgresql_embedded::setup()` neither adopts nor
reaps it, so `pg_ctl start` refused and only the second attempt booted (the
first probe happened to shut the orphan down). Fix — two guards in `boot()`
before `setup()`:

1. `pg-owner.json` claim — a pid marker written by `claim_data_dir`. A second
   live runtime (another `ledgermind-local`, the desktop sidecar, or a
   standalone `ledgermind-mcp`, which writes no `server.json`) is refused
   ("another local runtime (pid N) already owns this data dir"). Markers
   naming dead pids — or live pids that are plainly not a ledgermind binary
   (recycled pid) — are reclaimed. `server.json`'s pid is checked too so
   pre-marker servers still count as owners.
2. `reap_orphaned_postmaster` — reads `postmaster.pid`: dead or recycled pid
   → stale lockfile removed; live postmaster with no live owner → orphan →
   fast-stopped via the install's own `pg_ctl -m fast` (SIGINT fallback) and
   waited out (~ms, polled). Line 2 of `postmaster.pid` must match this data
   dir's `pg/data` (refuse otherwise), and any undecidable liveness/identity
   refuses rather than guesses — a lock we cannot classify is never removed.

Release ordering: `LocalRuntime::shutdown` stops the engine first, then
deletes the marker, so a racing boot sees a live owner rather than a
mid-shutdown "orphan". An `OwnerGuard` drops the marker on every boot-error
path.

## Repro commands + outputs

Harness: `scripts/local-plane-rehearsal.sh /tmp/hc10h-run2/data ./target/debug/ledgermind-local`
(fresh dir; PG 18.6.0 install dir pre-seeded from the Google Maven mirror —
`setup()` then touches no network). Executed end-to-end once, all cells green.

```
=== boot 1 (fresh dir) ===
serving at http://127.0.0.1:34133 (pid 26886)
local bootstrap complete tenant=5c543949-962a-470e-aa0f-cc0a89b36c48 schema=tenant_bootstrap_seed created=true

=== provision_company ===
state: ACTIVE steps: [ACTIVATED, CATALOG_RECORDED, CONTEXT_SEEDED, MAPPING_VERIFIED, MEMBERSHIP_APPLIED, SCHEMA_EXPANDED]
new tenant: 0d91073c-a0a0-5455-4407-9a25b72f9916 schema: tenant_0d91073ca0a0545544079a25b72f9916

=== v1 journal post + trial-balance ===
{"success":true,"aggregate_version":1,"execution_code":0}
debits: 2500.0000 credits: 2500.0000 balanced: True

=== v2 canonical write + idempotent replay ===
try1 replayed: False state: SUCCEEDED
try2 replayed: True state: SUCCEEDED

=== banking stage -> worker-driven parse/commit (seed tenant) ===
poll 1: COMMITTED

=== F-1: banking stage on the PROVISIONED tenant drains ===
prov-tenant poll 1: COMMITTED
F-1 PASSED: provisioned tenant drained to COMMITTED
```

F-2 cells:

```
=== F-2a: second live boot on the same dir is refused ===
ledgermind-local failed: configuration: another local runtime (pid 26886)
  already owns this data dir — refusing to start a second embedded postgres
F-2a PASSED: live owner refused

=== F-2b: kill -9 server (postmaster orphaned) -> immediate next boot succeeds ===
26886 Killed … ledgermind-local
orphan postmaster alive after kill -9 (expected)
WARN orphaned postmaster still holds the data-dir lock — stopping it (fast shutdown) pid=26913
local bootstrap complete tenant=5c543949-… created=false
post-restart debits: 2500.0000 balanced: True
F-2b PASSED: first boot after kill -9 succeeded with data intact   # single attempt, no retry

=== F-2c: SIGKILL the postmaster + server -> stale postmaster.pid removed ===
27075 Killed … ledgermind-local   (postmaster 27092 SIGKILLed first)
INFO removing stale postmaster.pid (dead pid) pid=27092
local bootstrap complete tenant=5c543949-… created=false
post-crash debits: 2500.0000 balanced: True                        # WAL crash recovery
F-2c PASSED
```

Refusal probes unchanged: `POST /auth/workspaces` → `BAD_USER_INPUT`
single-tenant refusal; `migration.open` → `FORBIDDEN operator_capability_required`;
unmapped `x-tenant-id` → `FORBIDDEN "Security Context Violation"`.

Rehearsal-script fix along the way (harness, not product): the seed tenant id
is a random v4 per data dir — `SEED_TENANT` is now derived from the minted
token's `active_tenant_context`/`tenant_mappings` instead of a hardcoded id,
and `server.json` waits match the spawned pid (stale files never count).

## What was NOT changed

- `apps/core/src/finance/jobs/**` — untouched; the fan-out lives in
  `local/embedded.rs` membership writes, host scoping semantics unchanged.
- `tasks.json`, `.github/` — untouched per lane protocol.
- No `*.patch` under `patches/` needed — every change is inside the allowed
  paths.

## Safety boundaries exercised

- Live postmaster + live owner → refused (F-2a).
- Live postmaster + dead owner → orphan reaped via `pg_ctl -m fast` (F-2b).
- Dead postmaster pid → stale `postmaster.pid` removed (F-2c).
- `postmaster.pid` naming a different data dir or an undecidable pid →
  boot refuses rather than signals an unclassified process.
- `pg-owner.json`/`server.json` pid must be a live ledgermind binary — a
  recycled non-ledgermind pid does not block boot forever.
- Claim is `O_EXCL` create-new; loser re-checks and sees the winner's live
  pid — no two-engines-one-dir window.
