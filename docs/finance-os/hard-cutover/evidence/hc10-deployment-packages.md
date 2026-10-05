# HC10-C — Deployment packages (post-integration)

Branch `finance-os-hard-cutover/hc10c-domain-coverage`, base `finance-os-hard-cutover/integration` @ `a433534`.

Documents the real packages as they exist on the integration tip — what the HC10 rehearsal assembles. Every claim below was verified against code/build config, not prior docs. Operator-facing forms of the same content live in `docs/deployment/` (`packages.md`, `local-desktop.md`).

## Binaries (`apps/core` — one crate, four `[[bin]]` entries)

| binary | Cargo | feature gate | role |
|---|---|---|---|
| `core` | `src/main.rs` (default) | none | the hosted API/server: axum app serving `/api/v1/*` + `/api/v2/finance/*` + `/graphql` + `/ws/chat` + `/health` on `0.0.0.0:8000` (port hard-coded — `main.rs:226`) |
| `core-worker` | `src/bin/core_worker.rs` | none | supervised finance worker fleet member — `jobs::standard_host` registry (lanes: AutomationsDue, RevenueScheduleScan, RecurringScan, BankingImports, MigrationBackfill + `intercompany.v1` inbox + `intercompany` outbox). Modes: default loop, `--once`, `--check-readiness` |
| `ledgermind-local` | `src/bin/ledgermind_local.rs` | `local` / `local-bundled` | headless local/desktop runtime — embedded Postgres (postgresql_embedded) + same routers + SPA fallback + `/mcp` |
| `ledgermind-mcp` | `src/bin/ledgermind_mcp.rs` | `local` | stdio JSON-RPC MCP server — proxies to a running `ledgermind-local` via `server.json`, or standalone via `local::boot` |

`cargo build --release` produces all four (feature-gated ones need `--features local`).

## `core` — hosted API process

Startup (`main.rs`): `Settings::from_env` (fail-fast — refuses to start on missing env) → `DbRegistry::from_settings` → `db::bootstrap` (catalog migrations → seed tenant → tenant-template provision; a restart is a success no-op) → `copilot::lm::bind_from_env_lenient` (non-fatal; unbound LM surfaces an internal error on copilot fields, per Req 2.2 posture) → `app_router_with` → serve on `0.0.0.0:8000` with graceful shutdown.

Router composition (`lib.rs:355–414` + `api/v2/mod.rs`):
- `GET /health` — the only unauthenticated route.
- `/api/v1/*` — full legacy table (accounts, contacts, journal-entries, reports/*, ledger*, overview, tax/*, copilot/* incl. `tools/invoke`, media/*) — ACTIVE_LEGACY, HC11 retirement.
- `/api/v2/finance/*` — 295 command routes + 244 reads + meta (capabilities/outcomes/identity) + `reads/core/*`.
- `/graphql` — 6 queries + 8 mutations (frozen perimeter: auth failures are GraphQL errors, never HTTP 401).
- `WS /ws/chat` — copilot realtime.
- `POST /dev/token` — DEV-ONLY, mounted only when `CORE_DEV_AUTH=1` AND `AUTH_SERVICE_ISSUER_URL` is unset (`main.rs`); never in production posture.
- CORS: `CORE_CORS_ORIGINS` env allowlist, deny-by-default headers (asserted verbatim in `infrastructure_gate.rs`).

### Env vars (`Settings::from_env` + runtime reads)

| var | required | consumer |
|---|---|---|
| `GLOBAL_CATALOG_{HOST,PORT,DB,USER,PASSWORD}` | yes | global catalog pool (tenant registry, migration state) |
| `TENANT_POOL_{HOST,PORT,DB,USER,PASSWORD}` | yes | pooled tenant schemas pool |
| `JWT_SIGNING_SECRET` | yes | HS256 verification (local/dev auth) |
| `AUTH_SERVICE_{ISSUER_URL,AUDIENCE,JWKS_URL}` | when set, canonical RS256 auth | JWKS verification; unset → dev-secret path |
| `CORE_DEV_AUTH` | no (`=1` dev only) | mounts `/dev/token` issuer |
| `CORE_CORS_ORIGINS` | no (defaults localhost:3000) | CORS allowlist |
| `COPILOT_LM_PROVIDER` | no (`mock`\|`azure_openai`) | LM binding |
| `AZURE_OPENAI_{ENDPOINT,API_KEY,DEPLOYMENT,API_VERSION}` | when provider=azure | LM calls |
| `AZURE_STORAGE_ACCOUNT_{NAME,URL,KEY}` | when vault=azure | media vault |
| `MEDIA_STORAGE_{BACKEND,ROOT}` + `MEDIA_CONTAINER` + `MEDIA_MAX_UPLOAD_BYTES` | no (defaults: `azure` when vault envs set else `local`, root `./media_store`, container `media`, 25MiB) | media backend — `media/backend.rs:31–34` |
| `REDIS_URL` | no | realtime fan-out |
| `FINANCE_WORKER_*` (11 vars) | only for `core-worker` | see worker row |

Topology: single process, stateless — one `core` per host can serve all tenants (routing resolves Pool vs Silo per tenant at request time). Readiness: `GET /health` + `db::bootstrap` having run (crash-fast if DBs unreachable at boot). External truth: readiness is liveness + config validation; no dedicated `/ready` route exists — the process panics before serving on misconfig.

## `core-worker` — supervised worker fleet member

Same env base (`GLOBAL_CATALOG_*`, `TENANT_POOL_*`) plus `FINANCE_WORKER_*`:

`FINANCE_WORKER_{ID,PRINCIPAL_ID,TENANTS,POLL_MS,CLAIM_LIMIT,MAX_INFLIGHT,LEASE_MS,HEARTBEAT_MS,TENANT_REFRESH_MS,READY_MAX_AGE_MS,DISABLED_CONNECTORS}` — all env, fail-fast like `core`.

Per tenant: claims `jobs` rows for registered JobBook ops (`agent.automation.run`, `agent.eval.run` — parks permanent `eval_model_unbound`, `revenue.billing.execute`, `revenue.recognition.execute`, `projects.recurring.generate`), drives lane drivers (automation due-scan, revenue schedule scan, projects recurring scan, banking import processing, migration backfill batches), claims `inbox_messages` (`intercompany.v1` → `IcInbox`), delivers `outbox_events` on the `intercompany` channel via `IcTransport`, stamps `worker_heartbeats`, and dead-letters exhausted claims. Zero effect connectors are registered — unclaimed effects stay APPROVED (truthful; `FINANCE_WORKER_DISABLED_CONNECTORS` parks lanes explicitly). SIGTERM → token shutdown → in-flight completes → STOPPED heartbeat → exit.

Readiness probe: `core-worker --check-readiness` → per-tenant JSON, exit 0/1 — requires a recent RUNNING heartbeat at `WORKER_SCHEMA_EPOCH` written through the worker's own identity (`host.rs:262–301` checks `to_regclass('worker_heartbeats')` + heartbeat age ≤ `FINANCE_WORKER_READY_MAX_AGE_MS`).

**Packaging gap (reported, not patched):** `apps/core/Dockerfile` builds only `--bin core` into `debian:trixie-slim` (EXPOSE 8000); `docker-compose.yml` has `core` + `web` services and no worker. `.github/workflows/rust-release.yml` builds `--bin core` only. There is no shipped worker artifact/service definition — the rehearsal needs `cargo build --release --bin core-worker` + a supervisor unit, or the image's build arg extended.

## Migrator — the operator surface

`finance/migration` exports 15 ops (`service.rs`): open, backup, rehearse_restore, preflight, quiesce, expand, backfill.batch, verify, external_scan, approve, activate, postcheck, status (+`list_operations`), rollback, resume — mutators gated by `migration:operate` scope.

**Publicly mounted** (everywhere `core` or `ledgermind-local` runs): `POST /api/v2/finance/commands/migration.{open,expand,verify,activate,rollback,resume}` + `migration.backfill.batch` via the `MigrationBackfill` worker lane.

**Library-only (no route, no lane — TEST-ONLY):** `migration.{preflight,quiesce,backup,rehearse_restore,external_scan,approve,postcheck,status,list_operations}` — see `hc10-domain-coverage.md` §4.1. The fenced §7 chain (quiesce/backup/rehearse/approve) is not drivable over HTTP; `transition.rs` keeps `VERIFIED→ACTIVATED` so the bare chain `open→expand→verify→activate` drives DISCOVERED→CANONICAL_ACTIVE today.

Upgrade sources (truthful): the same-tenant-schema legacy rows — `events`, `projected_ledger_entries`, `chart_of_accounts`, `tax_postings` — expanded/backfilled in place to `book_journals`/`book_journal_lines`; `external_scan` reports (never re-sends) parked `external_effects` + quarantined `inbox_messages`. There is no foreign-database import surface; "supported upgrade source" = an existing tenant schema in either storage plane.

## Storage planes (`db::routing`)

| plane | `Target` | when |
|---|---|---|
| Pooled | `Target::Pool { schema }` — tx-local `search_path` behind the SQL-safe identifier gate | tenant row in catalog without a dedicated DSN |
| Silo | `Target::Silo(conn)` — dedicated `DatabaseConnection`, template tables in `public` | tenant catalog row carries `db_connection_string` (ENTERPRISE_SILO); a misconfigured silo refuses to fall back to the pool |
| Local | embedded Postgres (zonky `postgresql_embedded`) at 127.0.0.1 — global_catalog + tenant_pool inside the data dir | `ledgermind-local` / desktop package |

Worker, HTTP, and migration ops all resolve the same target per tenant — the planes are interchangeable per tenant for the canonical surface.

## Clients

| package | artifact | consumes |
|---|---|---|
| `apps/web` | Vite build → `apps/web/dist` static SPA (`npm run build`) | `/api/v1/*` + `/api/v2/finance/*` via `packages/api-client` (`finance-v2.generated.ts` — 539 typed methods generated from the op catalog) |
| `apps/mobile` | Expo SDK 57 → EAS channels `development`/`preview`/`production` (`eas.json`); `expo export` web bundle also possible | same REST perimeter (`src/lib/api.ts`, SecureStore tokens, `expo/fetch` SSE for copilot runs) |
| `apps/desktop` | Tauri bundle — `scripts/prepare-desktop.sh` builds web + `ledgermind-local --features local-bundled,ocr`, stages `src-tauri/{web,binaries/ledgermind-local-<triple>}`, then `tauri build` | embeds `ledgermind-local` sidecar + serves the SPA from the same process |
| `packages/api-client` | TS library | generated typed client — the supported caller surface (HANDOFF §8 "use the shared api-client") |

## Local/desktop package — `ledgermind-local`

`local::embedded::run_server` (`local/embedded.rs`): boots postgresql_embedded at 127.0.0.1 inside `LEDGERMIND_DATA_DIR` (`local-bundled` embeds the PG archive for fully offline installers; plain `local` downloads+caches on first run), runs `db::bootstrap` for global_catalog + tenant_pool, provisions a `local-worker` service principal, runs `standard_host` in-process (poll 2s / claim limit 8 / lease 30s), writes `server.json` for discovery. `app_router_local` adds `/api/v1/local/{session,status,cloud/connect,cloud/disconnect}` + `GET /runtime-config.json` + `POST /mcp` + SPA static fallback, listens on `LEDGERMIND_LOCAL_PORT` (default 8480).

Env: `LEDGERMIND_{DATA_DIR,LOCAL_PORT,WEB_DIR,AUTH_*,CLOUD_LM_*,CLOUD_TOKEN*,LOCAL}`; the embedded runtime derives the catalog/pool URLs itself — no external Postgres needed. `ledgermind-mcp` (stdio) discovers the local server via `server.json` and proxies `POST /mcp` with a minted session, or boots standalone via `local::boot`. Optional `ocr` feature embeds `ocrs`/`rten` models (503 when model files absent — `scripts/fetch-ocr-models.sh`).

## Process topology (hosted)

```
web SPA / mobile / desktop → HTTPS → core (axum :8000)
                                        ├─ global_catalog DB (GLOBAL_CATALOG_*)
                                        ├─ tenant_pool DB    (TENANT_POOL_* or per-tenant silo DSN)
                                        ├─ Redis             (REDIS_URL — realtime fan-out)
                                        ├─ LM provider       (COPILOT_LM_PROVIDER + AZURE_OPENAI_*)
                                        └─ media vault       (AZURE_STORAGE_ACCOUNT_* or MEDIA_STORAGE_BACKEND=local)

core-worker ×N ──(same DB envs + FINANCE_WORKER_*)──→ tenant schemas
   claims jobs / lanes / inbox / outbox; heartbeats → worker_heartbeats
   probe: core-worker --check-readiness (per-tenant, exit 0/1)

operator ──→ POST /api/v2/finance/commands/migration.{open,expand,verify,activate,rollback,resume}
             (+ worker lane migration.backfill.batch)
             §7 operator ops: library-only — no public surface (gap, §4.1 of coverage doc)

agent harness ──stdio──→ ledgermind-mcp ──HTTP──→ POST /mcp on core/ledgermind-local
```

## Doc-vs-code discrepancies

- `apps/core/Dockerfile` + `docker-compose.yml` ship the API only — no `core-worker` binary or service; the worker is a first-class package per HANDOFF §8 but has no shipped artifact definition (reported as a gap for HC10 rehearsal).
- No dedicated readiness route on `core` — `/health` is liveness; readiness is crash-fast-at-boot semantics. The worker's real probe is `core-worker --check-readiness` (`worker_heartbeats`-backed), which exists and is correct.
- Migration tooling docs/handoff describe the full §7 chain; publicly only the bare chain is mounted (see coverage doc §4.1).
