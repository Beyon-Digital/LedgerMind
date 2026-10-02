# P12 — Foundation acceptance gate: evidence record

§22.4 structured record. This package is produced by the independent
integration-review lane; the reviewer did not implement any foundation code.
All commands below were run by the reviewer on the integration tip, in order,
one cargo process at a time. The shared `target/` dir was not touched.

## Task / revision identifiers

- Task: `P12` (integration-review lane, exclusive resource `integration-gate`)
- Base SHA (handoff baseline): `3e031d4e51cb1d385507b9aae432dee98e39c5ec`
- Integrated SHA reviewed: `0e179d85fb46f44648b69b7706b72282781dcbfa`
  (`finance-os/integration` tip at checkout; `ledger: P12 in_progress`)
- Contract version: `finance-os-contracts/1.0.0` (execution-plan.json)
- Reviewer branch: `devin/p12-foundation-gate`
- Date: 2026-10-02 (UTC)

## Environment

- OS: Linux (Devin VM), `uname -m`: x86_64
- Toolchain: `rustc 1.97.1 (8bab26f4f 2026-07-14)`, cargo same; node `v22.20.0`;
  npm via `npx turbo` workspaces
- DB engines (two distinct instances):
  - **Container suite (`tests-container`)**: `postgres:11-alpine` —
    `testcontainers-modules 0.12.1`'s `Postgres::default()` image, spawned
    per test by `finance_harness`/`common::start_postgres`. This is the
    engine the 188 container proofs ran against.
  - **Local-boot check**: PostgreSQL `17.11` (running container `veil-pg`,
    image `pgvector/pgvector:pg17`, published `0.0.0.0:5432`); databases
    `global_catalog` + `tenant_pool` created for this check.
  (NB: `tests/common/mod.rs` comments say "PostgreSQL 16" — the resolved
  image is actually `postgres:11-alpine`; comment is stale.)
- Docker: present (`docker info` exit 0) — container results are EXECUTED,
  none skipped; `SKIP_DOCKER_TESTS` was not set.

## §22.3 required commands — real output

All run from `apps/core`, sequentially, `CARGO_INCREMENTAL=0`.

| # | Command | Exit | Result |
|---|---------|------|--------|
| 1 | `cargo fmt --check` | **1** | Drift in **51** files — decomposed below; recorded gap, not a pass |
| 2 | `cargo test` | 0 | **160 passed / 0 failed / 0 ignored** (default suite incl. `finance::*` module wiring) |
| 3 | `cargo clippy --all-targets -- -D warnings` | 0 | Clean (dsir future-incompat cargo note only, as at baseline) |
| 4 | `docker info >/dev/null` | 0 | Engine present — gate precondition for #5 |
| 5 | `cargo test --manifest-path tests-container/Cargo.toml` | 0 | **188 passed / 0 failed / 0 ignored** across 25 test binaries |
| 6 | `cargo clippy --manifest-path tests-container/Cargo.toml --all-targets -- -D warnings` | 0 | Clean |

### Per-binary counts for command 5 (executed, not skipped)

Finance suites (149 tests — the gate's proof surface):

| Binary | passed/failed/ignored |
|--------|----------------------|
| finance_harness_faults | 3/0/0 |
| finance_harness_fixtures | 3/0/0 |
| finance_harness_gate | 2/0/0 |
| finance_harness_race | 3/0/0 |
| finance_harness_replay | 2/0/0 |
| finance_identity | 5/0/0 |
| finance_identity_provisioning | 7/0/0 |
| finance_context | 7/0/0 |
| finance_authorization | 14/0/0 |
| finance_commands | 21/0/0 |
| finance_posting | 14/0/0 |
| finance_jobs | 29/0/0 |
| finance_evidence | 20/0/0 |
| finance_workflow | 11/0/0 |
| finance_migration | 8/0/0 |

Per-lane claimed vs executed counts match exactly (P02: 13, P03: 12, P04: 7,
P05: 14, P06: 21, P07: 14, P08: 29, P09: 20, P10: 11, P11: 8).

Pre-existing suites (39 tests — regression surface):

`commands_integration` 1, `contacts_integration` 1, `copilot_evals` 1,
`copilot_integration` 3, `copilot_runs` 27, `db_routing` 1,
`reads_integration` 2, `vault_integration` 1, `schema_diff` 1,
`perf_bench` 1 — all passed. `schema_diff` is the proof that the registered
SeaORM migrations (including all finance fold-ins, 000114–000121 + catalog
000003/000004) reproduce the frozen Alembic-head goldens exactly.

### fmt drift decomposition (command 1)

51 files fail `cargo fmt --check`. Exact attribution:

- **12 pre-existing non-finance files** — unchanged since baseline `3e031d4`
  (verified via `git diff --name-only 3e031d4..HEAD`): `src/bin/ledgermind_mcp.rs`,
  `copilot/conversations/runner.rs`, `copilot/engine.rs`, `local/embedded.rs`,
  `local/http.rs`, `local/mod.rs`, `ocr.rs`, `main.rs`, `tax/{mod,pack,provider}.rs`,
  `workspaces/http.rs`. Baseline.json recorded this gap as "8 files" naming 7 —
  the recorded count was an undercount; the real pre-existing drift is 12 files.
- **39 finance/\*\* files** — new drift introduced by the merged lanes:
  commands×7, evidence×10, identity×3, jobs×1, migration×10, workflow×8.
  Note: `authorization`, `context`, and `posting` modules are fmt-clean.

This is a recorded gap per §22.3 ("report drift precisely"); P12 touches no
code, so the drift is documented, not fixed here. See `decision.md` for how
this factors into the verdict.

## Local-boot check (§22.3 step 3)

`./target/debug/core` (built from the reviewed SHA) started with the AGENTS.md
dev-auth env (`GLOBAL_CATALOG_*`/`TENANT_POOL_*` → `veil-pg`,
`JWT_SIGNING_SECRET=dev`, `COPILOT_LM_PROVIDER=mock`, `CORE_DEV_AUTH=1`,
`MEDIA_STORAGE_BACKEND=local`):

- Boot: `bootstrap complete seed_tenant=3e824b25-… created=true`, then
  `unified core listening on http://0.0.0.0:8000`. Bootstrap applied all
  registered migrations to a fresh seed tenant — including finance
  `m20261002_000114`–`000121` (tenant) and catalog `000003`/`000004`. This is
  a real end-to-end run of the registered migration chains, not a fixture.
- `GET /health` → **HTTP 200** `{"status":"ok"}` (the only unauthenticated
  route, per AGENTS.md)
- `POST /graphql` `{ __schema { queryType { name } } }` unauthenticated →
  **HTTP 200** `{"data":{"__schema":{"queryType":{"name":"RootQuery"}}}}`
- `POST /graphql` `getAccountBalances(tenantId:…)` unauthenticated →
  **HTTP 200** with GraphQL error `extensions.code=UNAUTHENTICATED`
  ("Missing authorization: no tenant context was resolved") — correct per
  AGENTS.md: auth failures inside GraphQL are GraphQL errors, never an HTTP
  401 short-circuit on `/graphql`.
- `GET /api/v1/accounts` unauthenticated → **HTTP 401**
  `{"error":{"code":"UNAUTHENTICATED","message":"missing bearer token"}}` —
  REST perimeter returns real 401s, as designed.
- `POST /dev/token` → 200, mints dev JWT scoped to `tenant_bootstrap_seed`.
- With the dev JWT: `getAccountBalances(tenantId)` → 200 `[]`;
  `GET /api/v1/accounts` → 200 `{"accounts":[]}` — authenticated path works
  end-to-end.

## Existing-clients check (§22.3 step 4)

- `npx turbo run lint --filter=@finops/web` → exit 0
  (`eslint . --ext .ts,.tsx --max-warnings=0`, 1/1 task, no cache hit).
- Web vitest contract suite (`{app,components,lib,src}/**` — the retained
  fixture tree per AGENTS.md) → **51 files, 276/276 tests passed**, 7.6s.

## Changed-surface sanity check

`git diff --stat 3e031d4..HEAD`: 240 files, +56,535 insertions, **0
deletions** — the foundation is purely additive. Outside
`docs/finance-os/**`, `apps/core/src/finance/**`, `apps/core/tests*/**`,
`apps/core/migrations/**`, the only touched files are `apps/core/src/lib.rs`
(one line: `pub mod finance;`) and `.kiro/specs/finance-os-backend/*`
(spec traceability). No existing code was modified or deleted.

## Limitations

- The fmt drift (command 1) is a real failing check on the integration tip;
  it is a hygiene gap, not a functional one — clippy/tests are clean. Called
  out in `decision.md`.
- Local boot exercised the dev-auth mode (`CORE_DEV_AUTH=1`); the canonical
  auth-service issuer path was not exercised (no auth service on this box).
- CORS gap (no PUT, no `idempotency-key`/`last-event-id` headers) is
  unchanged from baseline — a carried-forward known gap, not foundation-
  introduced.
- `SKIP_DOCKER_TESTS` unset for the container run; every finance test
  executed against real Postgres containers.
