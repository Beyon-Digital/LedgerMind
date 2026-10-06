# HC10-F evidence — local/embedded storage-plane rehearsal (HC-T18 last cell)

Lane: `finance-os-hard-cutover/hc10f-local-plane` off
`finance-os-hard-cutover/integration` (`66bece3`). HC10-B marked this cell
**BLOCKED (harness)** — the `local` feature is off in tests-container and the
zonky embedded-PG binaries were absent. This lane boots the **real**
`ledgermind-local` process on this box and proves the accepted contract
end-to-end on the embedded plane. Raw run log: `hc10-local-plane.log` (same
dir). Reproduction: `scripts/local-plane-rehearsal.sh`.

## Runtime under test

| Fact | Value |
|---|---|
| Binary | `target/debug/ledgermind-local` |
| Build | `cd apps/core && CARGO_INCREMENTAL=0 cargo build --features local --bin ledgermind-local` — needed the `embedded.rs` fixes in `patches/hc10f-local-boot-fixes.patch` to compile/boot |
| Embedded PG | postgresql_embedded 0.21 → Zonky `postgres-linux-x86_64.txz` 18.6.0, installed to `<data>/pg/install/18.6.0/{bin,lib,share}` |
| Data dir | `/tmp/hc10f/data` (fresh) |
| Serving | `127.0.0.1:<ephemeral>` via `--port 0`; `server.json` discovery file |
| Session | `POST /api/v1/local/session` → HS256 JWT (signing secret `<data>/local-signing-secret`), claims `{sub, active_tenant_context, tenant_mappings}` |

## Coverage matrix — per cell

| Cell | What ran | Result |
|---|---|---|
| **Build** | cold `--features local` build | **PASS** after patch (2 compile/boot defects found — see Patch files) |
| **Boot** | fresh data dir; `setup()` seeded install dir → `init_data_plane` → `db::bootstrap` catalog + `tenant_bootstrap_seed` template; `local bootstrap complete … created=true`; worker principal `d72e86e0-…` bound | **PASS** (needed all 3 patch hunks) |
| **Provision** | `POST /api/v2/finance/identity/provision-company` `{organization.kind=new, preferences{INR,IN,FY Apr,service}, Asia/Kolkata}` → op `197b01fd` **ACTIVE**, `completed_steps` = all 6 (CATALOG_RECORDED→SCHEMA_EXPANDED→CONTEXT_SEEDED→MAPPING_VERIFIED→MEMBERSHIP_APPLIED→ACTIVATED); tenant `79672e65-…` ACTIVE/STARTUP_POOL → schema `tenant_79672e65e75c3019793808ae68be3e9b`; `legal_entity_profile` GENERIC_SME/SEEDED/INR, 9 starter `chart_of_accounts` rows, `books`=0, `fiscal_periods`=0; membership `11111111-…`→entity `5ae4988a-…` COMPANY_OWNER ACTIVE | **PASS** |
| **Journey (exact money)** | `POST /api/v1/journal-entries` (Dr 6500 Office supplies 2500.00 / Cr 1000 Cash) → `success:true`; `GET /api/v1/reports/trial-balance` → `total_debits=total_credits=2500.0000`, `balanced:true`, NUMERIC(28,4) rendering intact. Canonical v2 writes on the same plane: `core.accounts.upsert` → SUCCEEDED `account_id=150ba747-…` deterministic; replay same `idempotency_key` → `replayed:true`, state SUCCEEDED (no double-apply). `banking.account.open` → ACTIVE `61c83800-…` | **PASS** |
| **Worker** | `banking.import.stage` (76-byte CSV, sha256 `11bd19…`) enqueues `banking.import.process` in-tx; embedded worker `local-worker-20316` (`worker_heartbeats` RUNNING, pass_count climbing, `entities:1`) claims the job → drives `import.parse` + `import.commit` as canonical commands — all three receipts SUCCEEDED; job `SUCCEEDED {"ok":true}` attempts 0; import `COMMITTED`, `stats:{parsed:2,malformed:0,total_rows:2}`, `evidence_id` recorded | **PASS** on the seed entity. **Finding F-1**: the local worker principal is bound to the seed entity only — a job staged on the provisioned tenant stayed `QUEUED` (no lane coverage). Not a contract breach (worker is boot-scoped by design per `local/embedded.rs`), but worth surfacing for multi-tenant local UX. |
| **Restart boundary** | `kill -9` on `ledgermind-local` mid-run → orphaned embedded postmaster survives holding the data-dir lock → first restart `pg_ctl: another server might be running` (the probe triggers the orphan's fast shutdown) → **second attempt boots clean**: `local bootstrap complete … created=false` (no double-apply), same tenant id, fresh session mint, trial-balance still `2500.0000=2500.0000 balanced`, import still COMMITTED, all `command_receipts` preserved, new heartbeat `local-worker-22857` RUNNING | **PASS with quirk** — state intact and worker resumes; restart needs one retry after SIGKILL because postgres is orphaned, not reaped (finding F-2) |
| **Refusal** | `POST /auth/workspaces` → `BAD_USER_INPUT` "the local runtime is single-tenant — the workspace provisioned at boot is already active"; `x-tenant-id` not in `tenant_mappings` → `FORBIDDEN` "Security Context Violation" (pure claims check, holds on the local plane); `migration.open` → `FORBIDDEN: operator_capability_required`; `journal.post` (no book) → `INVALID_REQUEST: book_unresolved` | **PASS** — every probed limit fails typed, nothing silently succeeds |
| **Upgrade (stretch)** | `migration.*` ops are mounted on the local v2 router but refuse `operator_capability_required`: `OWNER_SCOPES`/`local_scopes()` deliberately omit `migration:operate`, and no operator fixture exists on the local plane | **EXPLICIT LIMITATION** — DISCOVERED→CANONICAL_ACTIVE cannot run locally without an operator grant; documented, not a failure (matches HC10-B's scope model) |

## Verified results — commands + digests

Build & boot:

- `cargo build --features local --bin ledgermind-local` → finished debug, ~2m36s incremental after patch.
- `ledgermind-local --data-dir /tmp/hc10f/data --port 0` → `server.json{port,pid,origin}`; boot log: `starting embedded postgres … port=42279`, `schema "tenant_bootstrap_seed" already exists` + migration notices, `local bootstrap complete tenant=fc8bc404-a3ff-4cdb-bd19-1a752fe3fdad schema=tenant_bootstrap_seed created=true`, `local finance worker principal bound`, `local ledgermind serving origin=http://127.0.0.1:46447`.
- Maven Central `repo1.maven.org` returned **HTTP 429** for the zonky jar → seeded `pg/install/18.6.0/` from Google mirror `maven-central.storage-download.googleapis.com` (200). `postgresql_embedded::setup()` skips ALL network once a semver-named install dir exists.

Journey + worker + restart digests (key rows):

- `command_receipts` (seed schema): `banking.account.open|stage|parse|commit` all SUCCEEDED; `core.accounts.upsert` SUCCEEDED.
- `jobs` (seed): `banking.import.process` `SUCCEEDED`, `result={"ok":true}`, `attempts=0`.
- `worker_heartbeats` (seed): `local-worker-20316` RUNNING `pass_count=185`, `entities:1`; after restart `local-worker-22857` RUNNING.
- `global_catalog.tenants`: both `fc8bc404→tenant_bootstrap_seed` and `79672e65→tenant_79672e65…` ACTIVE/STARTUP_POOL.
- `entity_memberships`: user→seed COMPANY_OWNER, SP `d72e86e0`→seed DATA_ENTRY, user→new COMPANY_OWNER — all ACTIVE.

## Patch files (shared-surface changes this lane cannot land)

`patches/hc10f-local-boot-fixes.patch` — three hunks in
`apps/core/src/local/embedded.rs`, all REQUIRED to boot at tip `66bece3`:

1. **`use sea_orm::{ConnectionTrait, TransactionTrait};`** — commit `3f3cd77`
   added `.execute/.query_one/.begin` calls without importing the traits;
   `local` is off in default builds so CI never compiled it (E0599). Real
   defect, zero-risk fix.
2. **Seed `workspace_preferences` before `map_existing_tenant`** — the
   bootstrap seed schema never gets a preferences row, so
   `seed_mapped_profile` fails "legacy tenant has no preferences row" →
   entity maps PROVISIONING → `register_service_principal` FORBIDDEN
   "entity is not active" → **boot abort**. Seeds
   `('INR','IN',1,'service') ON CONFLICT (singleton) DO NOTHING` — the
   documented single-tenant defaults (`POST /auth/workspaces` refuses with
   "the workspace provisioned at boot is already active", so INR/IN is the
   only honest default).
3. **`global_catalog.users` row for `LOCAL_USER_ID`** — `entity_memberships`
   has a FK to `global_catalog.users` and no users row exists for the local
   principal (`bind_profile` never runs in local mode) → boot abort on the
   membership upsert. Inserts a `local-owner@local.invalid` placeholder
   `ON CONFLICT (id) DO NOTHING`.

## Findings for the controller

- **F-1 — worker entity scope**: `local_worker_principal` registers the
  worker service-principal on the seed entity only; `worker_heartbeats.diag
  .entities=1`. A `banking.import.process` job staged on a second
  provisioned tenant stays QUEUED forever (observed >10s while the seed-tenant
  equivalent committed in <3s). If multi-tenant local is ever a product
  goal, the worker needs per-entity membership fan-out or a documented
  single-entity scope. `/auth/workspaces` already refuses second tenants,
  so the gap is only reachable via `provision-company` — arguably
  provision-company should refuse on local too, or the worker scope is the
  documented ceiling.
- **F-2 — SIGKILL leaves orphaned postmaster**: `ledgermind-local` cannot
  reap postgres on SIGKILL (nothing can), and the next boot's `setup()`
  does not adopt or reap the orphan — `pg_ctl` refuses while the orphan
  holds `postmaster.pid`, and the probe itself triggers the orphan's
  shutdown. Net: restart-after-crash needs exactly one retry. A
  PID-file-aware `pg_ctl stop -m fast` fallback in `setup()` (or a loop
  retry in `ledgermind_local.rs`) would make crash recovery single-attempt.
- **F-3 — `local` feature uncompile-checked**: the integration tip did not
  compile with `--features local` (E0599). Consider a CI check job or a
  `cargo check --features local` in the container suite to keep the plane
  buildable between rehearsals.

## Environment notes

- Box: Linux, no Docker needed (real process, not testcontainers).
- Zonky jar ships `initdb`/`pg_ctl`/`postgres` only — system `psql` 14
  client used for read-only verification; zero writes outside the API
  surface except the two bootstrap-defect compensations inside the patch
  (which run inside the runtime, not against it).
- Self-minted HS256 JWT (data-dir signing secret + extra `tenant_mappings`
  entry) used to drive `x-tenant-id` calls on the provisioned tenant —
  legitimate inside the loopback trust boundary; the same token with an
  UNMAPPED tenant id correctly refused `FORBIDDEN`.
