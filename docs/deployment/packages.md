# Deployment — production packages

LedgerMind ships four binaries from `apps/core` plus static/client artifacts. This page is the operator reference for the hosted topology; the local/desktop package is in `local-desktop.md`. Verified against `a433534` (`finance-os-hard-cutover/integration`).

## Artifacts

| package | artifact | build |
|---|---|---|
| API server | `core` binary | `cargo build --release --bin core` (CI: `.github/workflows/rust-release.yml`, x86_64-unknown-linux-gnu; image: `apps/core/Dockerfile` → `debian:trixie-slim`, `EXPOSE 8000`, built with `--features ocr`; run `scripts/fetch-ocr-models.sh` before `docker compose build` or the build stops at its model guard) |
| Finance worker | `core-worker` binary | `cargo build --release --bin core-worker` — ships in `apps/core/Dockerfile` and `docker-compose.yml` (`core-worker` service) since HC10-D; deploy as its own supervised unit; same image, same `ocr` build |
| Web SPA | `apps/web/dist` | `npm --prefix apps/web run build` |
| Mobile app | EAS builds | `apps/mobile/eas.json` channels `development`/`preview`/`production` |
| Desktop app | Tauri bundle | `scripts/prepare-desktop.sh` then `npm --prefix apps/desktop run tauri -- build` |
| MCP server | `ledgermind-mcp` | `cargo build --release --bin ledgermind-mcp --features local` |

## Required environment

`Settings::from_env` is fail-fast — `core` refuses to boot on missing vars.

| var | requirement |
|---|---|
| `GLOBAL_CATALOG_{HOST,PORT,DB,USER,PASSWORD}` | required — global catalog (tenant registry, migration operations) |
| `TENANT_POOL_{HOST,PORT,DB,USER,PASSWORD}` | required — pooled tenant schemas |
| `JWT_SIGNING_SECRET` | required — HS256 path (dev/local auth) |
| `AUTH_SERVICE_{ISSUER_URL,AUDIENCE,JWKS_URL}` | canonical RS256 auth when set; leave unset for the dev-secret path |
| `CORE_CORS_ORIGINS` | optional; defaults `http://localhost:3000, http://127.0.0.1:3000` |
| `CORE_DEV_AUTH=1` | dev only — mounts `POST /dev/token`; **never** combine with a configured `AUTH_SERVICE_*` |
| `COPILOT_LM_PROVIDER` | `mock` or `azure_openai`; azure needs `AZURE_OPENAI_{ENDPOINT,API_KEY,DEPLOYMENT,API_VERSION}` |
| `AZURE_STORAGE_ACCOUNT_{NAME,URL,KEY}` | media vault (azure backend) |
| `MEDIA_STORAGE_{BACKEND,ROOT}`, `MEDIA_CONTAINER`, `MEDIA_MAX_UPLOAD_BYTES` | defaults: `azure` when vault envs set else `local`, `./media_store`, `media`, 25MiB |
| `REDIS_URL` | realtime fan-out |

`core-worker` takes the same DB envs plus `FINANCE_WORKER_{ID,PRINCIPAL_ID,TENANTS,POLL_MS,CLAIM_LIMIT,MAX_INFLIGHT,LEASE_MS,HEARTBEAT_MS,TENANT_REFRESH_MS,READY_MAX_AGE_MS,DISABLED_CONNECTORS}`.

## Topology

`core` listens on `0.0.0.0:8000` (fixed) serving `/health`, `/api/v1/*`, `/api/v2/finance/*`, `/graphql`, `/ws/chat`. One process serves every tenant — `db::routing` picks **Pool** (tx-local `search_path` to the tenant schema in `TENANT_POOL_*`) or **Silo** (the tenant's own `db_connection_string`; a bad silo refuses to fall back to the pool) per request.

`core-worker` is a fleet member, not a singleton: N replicas all claim against the same tenant rows. It runs the job lanes (automations-due, revenue schedule scan, projects recurring scan, banking imports, migration backfill), the `intercompany` inbox/outbox, heartbeats, and dead-letters. SIGTERM drains in-flight rows then exits.

## Probes

- API: `GET /health` (liveness). Boot is crash-fast — the process panics before serving if either DB target is unreachable, so a listening `:8000` implies bootstrapped state.
- Worker: `core-worker --check-readiness` — per-tenant JSON, exit 0/1; requires a recent RUNNING row in `worker_heartbeats` at the expected schema epoch (max age `FINANCE_WORKER_READY_MAX_AGE_MS`).

## Migration operations (hosted)

Drive DISCOVERED→CANONICAL_ACTIVE over the API:

```
POST /api/v2/finance/commands/migration.open       # claim operation
POST /api/v2/finance/commands/migration.expand     # plan/expand
POST /api/v2/finance/commands/migration.verify     # verify backfilled state
POST /api/v2/finance/commands/migration.activate   # flip tenant canonical
POST /api/v2/finance/commands/migration.rollback   # roll back
POST /api/v2/finance/commands/migration.resume     # resume interrupted op
```

`migration.backfill.batch` executes on the worker (`MigrationBackfill` lane, self-claiming) — run a `core-worker` during any cutover. Mutations require the `migration:operate` scope.

The fenced §7 operator steps are mounted as commands since HC10-D: `POST /api/v2/finance/commands/migration.{preflight,quiesce,backup,rehearse_restore,external_scan,approve,postcheck,status}` — the full fenced cutover chain is drivable over the public API (proven in `tests-container/tests/v2_operator_surface.rs`).
