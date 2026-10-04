# Deployment runbook — self-hosted / local

Normative basis: handoff §18 (migration/rollout), §19.3 (deployment
maturity — four modes), §19.4 (OSS readiness), AGENTS.md env matrix.

Deployment modes (name the one you're running — the modes differ):

| Mode | Shape | Notes |
| --- | --- | --- |
| local / offline | `ledgermind-local` / `core --local` | loopback-only, local signing secret (`<LEDGERMIND_DATA_DIR>/local-signing-secret`, mode 0600), `LEDGERMIND_WEB_DIR` static SPA, port `LEDGERMIND_LOCAL_PORT` (default 8480) |
| self-hosted single instance | one `core` process + PostgreSQL | API and worker passes in the same process; SSE fanout lossless; simplest production posture |
| self-hosted API + workers | N `core` instances on the same databases | supported — worker fencing is proven (`finance_operations.rs`); SSE live events degrade to resync (see `drain-restart-health.md`) |
| managed multi-instance | external LB + N instances | same as above plus your platform's health probes; readiness endpoint is still a documented gap (finding F-01) |

## 1. Environment matrix

`Settings::from_env()` is fail-fast: it names the **first** missing/empty
variable and refuses to boot, in `{PREFIX}_{HOST,PORT,DB,USER,PASSWORD}`
order. No defaults, no half-configured pools.

### Required — both database targets

| Variable | Required | Meaning |
| --- | --- | --- |
| `GLOBAL_CATALOG_{HOST,PORT,DB,USER,PASSWORD}` | **yes** | identity + routing database (`global_catalog` schema lives here) |
| `TENANT_POOL_{HOST,PORT,DB,USER,PASSWORD}` | **yes** | tenant storage pool (one `fin_t_*` schema per tenant) |

The pool user needs: `CREATE SCHEMA`, owner of both target databases,
extension creation (`uuid-ossp`, `pgcrypto`) on the pool database —
template application runs `CREATE EXTENSION IF NOT EXISTS` equivalents
inside each tenant schema's public fallback.

### Auth

| Variable | Required | Meaning |
| --- | --- | --- |
| `JWT_SIGNING_SECRET` | yes for REST/`/ws/chat` | HS256 verification secret for session tokens |
| `AUTH_SERVICE_ISSUER_URL` | production path | external issuer (RS256 `ExternalVerifier` + JWKS) |
| `CORE_DEV_AUTH` | dev only | `1` mounts `POST /dev/token` (real JWT mint) — **never in production** |
| `CORE_CORS_ORIGINS` | as needed | comma-separated browser origins; unset = same-origin only |

### Copilot (optional by design — §19.4)

| Variable | Required | Meaning |
| --- | --- | --- |
| `COPILOT_LM_PROVIDER` | no | `mock` \| `azure_openai` \| `hosted`. Unset/invalid → copilot degrades, **boot unaffected** (`bind_from_env_lenient`). |
| `AZURE_OPENAI_{ENDPOINT,API_KEY,DEPLOYMENT,API_VERSION}` | iff `azure_openai` | all four required; the first missing is named in `CopilotConfigError` |
| `LEDGERMIND_CLOUD_{LM_BASE_URL,MODEL,TOKEN}` (+ `LEDGERMIND_CLOUD_TOKEN_FILE`) | iff `hosted` | local-mode hosted cloud session |

`mock` is a first-class provider: bookkeeping and all ledger flows run
with zero AI credentials — proven by
`bookkeeping_runs_with_mock_provider_and_no_paid_ai_credentials`
(full `post_journal` commit + replay under `mock`, and `azure_openai`
without keys failing closed on `AZURE_OPENAI_ENDPOINT`).

### Media / vault / realtime

| Variable | Required | Meaning |
| --- | --- | --- |
| `MEDIA_STORAGE_BACKEND` | no | `local` \| `azure` (default `azure` when vault envs set, else `local`) |
| `MEDIA_STORAGE_ROOT`, `MEDIA_CONTAINER`, `MEDIA_MAX_UPLOAD_BYTES` | per backend | local root dir / container name / 25 MiB default cap |
| `AZURE_STORAGE_ACCOUNT_{NAME,URL,KEY}` | iff azure media | vault credentials |
| `REDIS_URL` | declared | cross-instance chat fan-out transport (default `redis://localhost:6379`; see `drain-restart-health.md` F-03 — the subscriber loop is not wired yet; harmless if absent) |

### Local mode only

| Variable | Meaning |
| --- | --- |
| `LEDGERMIND_DATA_DIR` | state dir (default platform dir `app.ledgermind.desktop`) — holds `local-signing-secret` (0600) + `cloud-session.json` |
| `LEDGERMIND_LOCAL_PORT` | serve port, default 8480 |
| `LEDGERMIND_WEB_DIR` | built SPA dir to serve |
| `LEDGERMIND_LOCAL` | forces local mode |
| `LEDGERMIND_CLOUD_TOKEN_FILE` | persisted cloud session token path |

## 2. Bootstrap order (what `core` does at boot — `src/main.rs`)

1. `Settings::from_env()` — fails fast on the first missing variable.
2. `DbRegistry::from_settings` — opens catalog + tenant_pool pools.
3. `db::bootstrap(&registry)` — **idempotent**, in order:
   a. `global_catalog` migrations to head (dedicated connection — never
      the shared pool, so session `search_path` can't leak);
   b. `tenants` seed row lookup-before-insert (`Seed Tenant`,
      `tenant_bootstrap_seed`);
   c. `provision_startup_pool_tenant` for the seed schema —
      `CREATE SCHEMA IF NOT EXISTS` + template apply + catalog mark.
4. `copilot::lm::bind_from_env_lenient()` — non-fatal by design.
5. axum serve `0.0.0.0:8000` with graceful shutdown on SIGTERM.

Re-running bootstrap is a success no-op — verified by the container proof.
Boot order matters: **never** point the app at databases where step 3a
hasn't completed; migrations run at boot, not as a separate job.

## 3. Per-tenant template application

A new pooled tenant is created by `provision_startup_pool_tenant(registry,
tenant_id, schema_name)` (`src/db/provision.rs`):

1. `assert_safe_schema_name` — the schema identifier is grammar-checked
   before any SQL is built.
2. `CREATE SCHEMA IF NOT EXISTS "<schema>"` on a **dedicated** pool
   connection.
3. `apply_tenant_template` — the whole `tenant_template` migration set in
   ONE outer transaction whose first statement is
   `SET LOCAL search_path TO "<schema>", public` (public is required for
   `uuid-ossp`). Each tenant schema carries its own `seaql_migrations`
   version rows.
4. `UPDATE global_catalog.tenants SET target_schema_name` — the ONLY
   catalog write, strictly after storage exists; then the resolve cache
   entry is invalidated.

Onboarding flow today: the catalog `tenants` row is inserted by the
provisioning caller (bootstrap does it for the seed tenant); the function
above is the only supported way to create tenant storage — never create
schemas by hand.

## 4. Migration rehearsal procedure (P11 operator semantics)

Rollout changes go through `finance::migration`'s typed operation
lifecycle — see `docs/finance-os/rollout/operator-runbook.md` for the full
API surface (`service::{open,expand,run_backfill_once,resume,verify,
activate,rollback}_operation`). The operational contract:

```
PLANNED → EXPANDED → BACKFILLING → VERIFYING → VERIFIED → ACTIVE
                                                    ↘ ROLLED_BACK
```

- **open** — registers the operation + target revision.
- **expand** — applies additive DDL (never destructive; additive tables
  may coexist with the old read path).
- **backfill** — bounded, resumable batches (`run_backfill_once` is the
  resumable unit; zero-dup layering makes re-entry safe). Do NOT hold a
  catalog row lock across an unbounded backfill (§18.3). Replay runs under
  the `migration-replay` service principal — never a human's authority.
- **verify** — the seven-check battery must pass before activation is
  even offerable.
- **activate** — **approval-bound**: `activate_operation(registry, ctx,
  operation_id, approval_id)` requires a P10 approval record naming the
  operation. There is no unapproved activation path. This runbook never
  performs activation — §25 R01 "no production activation without
  authority"; a release-authority record (R03) is the precondition.
- **rollback** — pre-activation only: `{PLANNED..VERIFIED, FAILED} →
  ROLLED_BACK`. It disables the capability and leaves additive tables
  intact — it never deletes rows. After activation (or once new financial
  postings exist), forward repair is the only rollback (§18.4).

### Rehearsal checklist before any production activation

- [ ] Fresh `pg_dump` of BOTH databases + the restore exercise in
      `backup-restore.md` succeeded on this exact archive.
- [ ] The operation's expand DDL reviewed for §18.3 constraints
      (`CREATE INDEX CONCURRENTLY` cannot run inside the tenant migration
      transaction — it needs a maintenance-window index build or a
      separate non-transactional operator).
- [ ] `lock_timeout`/`statement_timeout` configured per operation.
- [ ] Backfill verified resumable on a rehearsal tenant (kill mid-batch,
      resume, zero duplicates).
- [ ] Verify battery green on the rehearsal target.
- [ ] Rollback path rehearsed to `ROLLED_BACK` on a copy.
- [ ] Approval record id referenced in the change ticket BEFORE
      `activate_operation` is invoked — the API requires it anyway.
- [ ] Migration evidence + operator instructions stored outside the
      database being migrated (§18.4), with no tenant secrets in tickets.

## 5. Upgrade procedure

1. Dump both databases + media store; run the restore rehearsal.
2. Deploy the new binary to one instance; boot applies idempotent catalog
   migrations (additive/expand side only — anything beyond expand goes
   through the P11 lifecycle above).
3. Watch boot logs for `Settings` failures — a missing env var blocks
   that instance only.
4. Template revisions apply per-tenant lazily at provisioning or on the
   tenant-template apply step — tenants do not share one version row.
5. Roll forward the remaining instances one at a time
   (`drain → start → readiness check → rejoin`).

## 6. Do not list

- Do not run `CREATE INDEX CONCURRENTLY` inside a tenant migration
  transaction (§18.3).
- Do not delete posted rows / truncate a live projection / drop a
  populated financial table as "rollback" (§18.4).
- Do not treat `/health` as readiness (F-01).
- Do not expose `POST /dev/token` outside local/dev (it's a real mint).
- Do not claim SSE fanout proves worker recovery (§19.3; the fencing
  proofs do).
- Do not activate a migration without the approval record (§25 R01).
