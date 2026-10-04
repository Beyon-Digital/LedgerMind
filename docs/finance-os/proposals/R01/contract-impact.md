# R01 — contract impact

**Verdict: none.** This lane changes no code, no schema, no API, and no
shared contract.

- **Shared contracts (`docs/finance-os/contracts/v1/`)** — untouched.
- **API surface** — untouched. `GET /health` semantics are *documented* as
  liveness-only (they already were; `src/rest/health.rs` always returned
  `{"status":"ok"}`). No endpoint added/removed/changed.
- **DB schema** — untouched. The restore rehearsal applies the existing
  `global_catalog` + `tenant_template` migration sets verbatim and only
  *reads* them after restore (digest comparison). No revision added.
- **Module registry** — untouched. `finance_operations.rs` imports
  `core_lib::finance::*` directly; all modules it uses are already merged
  in `src/finance/mod.rs`. No `#[path]` shims, no `pub mod` additions.
- **Env vars** — untouched. The env matrix in
  `operations/deployment-runbook.md` documents variables the code already
  reads; none were added or renamed.
- **`execution-plan.json`, `TASKS.md`, `progress.json`,
  `migrations.json`** — controller-owned; untouched.

## Downstream notes (not contract changes)

- Findings F-01/F-02/F-03 (`registration.md`) describe gaps that *would*
  be contract-touching when implemented (a readiness route, a Redis
  Streams fanout transport). They are documented for the owning lanes;
  this lane does not implement them.
- The operations docs name the deployment modes from §19.3
  (local/offline, self-hosted single instance, self-hosted API+workers,
  managed multi-instance) — terminology for release docs (R03) to reuse.
