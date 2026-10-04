# E07 — Registration requests (controller-owned surface)

Everything below lands in `controller_owned_paths`; nothing else in the
lane touches those files. The module compiles standalone today via the
`#[path]`-include shim inside
`apps/core/tests-container/tests/finance_close.rs` — identical bytes to
the post-wiring build (`super::` resolves under `close`, `crate::`
through the test's shim tree which maps `finance::{context, commands,
evidence, workflow, authorization, reporting}` onto the real
`core_lib::finance::*` modules so cross-lane types match exactly).

## 1. `apps/core/src/finance/mod.rs`

```rust
pub mod close;
```

(add the line alphabetically between `books`/`commercial` and whatever
follows; `finance/close/mod.rs` carries its own doc-comment.)

## 2. `apps/core/migrations/tenant_template/` — allocate + register

Request: **tenant_template `000148`** (migrations.json head is
`m20261004_000147_create_finance_assets`, `next_unallocated`
`000148`). Migration package
`docs/finance-os/proposals/E07/migrations/m20261004_0000ALLOCATE_create_finance_close.{rs,sql}`
— rename `0000ALLOCATE` → the allocated revision, register the `mod` +
`Box::new(...)` lines after the E03 `m20261004_000147` entries in
`apps/core/migrations/tenant_template/src/lib.rs`. The `.sql` is
byte-identical to
`apps/core/src/finance/close/migrations/tenant.sql`
(`include_str!`ed as `close::ddl::TENANT_DDL`; `diff` verified).

DDL is idempotent (`CREATE TABLE IF NOT EXISTS`, `CREATE INDEX IF NOT
EXISTS`, `CREATE OR REPLACE FUNCTION`, `DROP TRIGGER IF EXISTS` +
`CREATE TRIGGER`); VARCHAR+CHECK vocab — no new enum types, no
`CREATE INDEX CONCURRENTLY`. Tenant-local tables on every plane;
tenants that never run a close simply carry empty tables.

Nine tables:

- `close_definitions` — the versioned close contract: `code`, `name`,
  `accountable_owner`, `evidence_required`/`waive_soft` exception
  policy, `required_signoffs`, status `DRAFT|ACTIVE|RETIRED`, `version`
  (monotonic, +1 per revise), `created_command_id`, CAS guard +
  `UNIQUE(entity_id, book_id, code)`.
- `close_definition_checks` — the check set per definition version:
  `(check_key, ordinal, kind, level, params, evidence_required,
  waivable)`; append-only — a revise writes a NEW set under
  `definition_version + 1`, never mutates history.
- `close_runs` — one run per (definition, period) attempt: status
  `OPEN|COMMITTED|REOPENED|ABANDONED`, `committed_operation_id`,
  `reopen_operation_id`, CAS guard, idempotency UNIQUE on
  `(entity_id, idempotency_key)`.
- `close_readiness_snapshots` — an ordered evaluation SET (never a
  percentage): `for_commit` flag distinguishing the gate's own
  attestation from eval snapshots; append-only.
- `close_readiness_results` — one row per (snapshot, check_key):
  `kind`, `level`, `verdict` (`PASS|FAIL|WAIVED|UNAVAILABLE`), the
  `source_version` JSONB token it was evaluated against, `detail`,
  `evaluated_at`; append-only — `STALE` is derived at read time, never
  stored.
- `close_signoffs` — signoff facts attesting a stored snapshot's
  verdict set: `snapshot_id`, `principal_id`, `statement`; append-only.
- `close_run_evidence` — evidence links bound to a run/check:
  `evidence_id`, `check_key` (NULL = run-level); append-only.
- `close_invalidations` — the reopen ledger: one row per dependent
  artifact invalidated (`READINESS_SNAPSHOT|REPORT_SNAPSHOT|PERIOD_MARK`)
  with `subject_id`, `reopen_operation_id`; append-only — the
  invalidation is recorded, the artifact is NEVER mutated.
- `close_period_epochs` — per-(entity,book,period) epoch watermarks:
  `close_epoch` bumps on `CLOSED`, `reopen_epoch` bumps on reopen —
  downstream consumers detect "the world moved" without reading the
  ledger; CAS guard on bumps.

Guards mirroring P07/P10 style:

- `close_readiness_snapshots`, `close_readiness_results`,
  `close_signoffs`, `close_run_evidence`, `close_invalidations`,
  `close_definition_checks` — `BEFORE UPDATE OR DELETE` deny
  (`close_append_only`).
- `close_definitions` — frozen identity columns + status transitions
  `DRAFT→ACTIVE→RETIRED` only + `row_version +1` CAS
  (`close_definitions_guard`) + delete-deny.
- `close_runs` — frozen identity + terminal-state transitions +
  `row_version +1` CAS (`close_runs_guard`) + delete-deny.
- `close_period_epochs` — monotonic bump-only
  (`close_period_epochs_guard`) + delete-deny.

No `global_catalog` migration is needed — all capabilities already
exist (`entity:manage`, `period:close`, `period:reopen`); the
controller's `000005` slot stays unused.

## 3. Command dispatch table

| `command_type` | handler (`close::service`) | capability | `CommandTarget` |
|---|---|---|---|
| `close.definition.create` | `definition_create` | `entity:manage` | `close_definitions/{entity_id}:{book_id}:{code}` |
| `close.definition.revise` | `definition_revise` | `entity:manage` | `close_definitions/{definition_id}` |
| `close.definition.activate` | `definition_transition` | `entity:manage` | `close_definitions/{definition_id}` |
| `close.definition.retire` | `definition_transition` | `entity:manage` | `close_definitions/{definition_id}` |
| `close.run.open` | `run_open` | `period:close` | `close_runs/{definition_id}:{period_id}` |
| `close.readiness.evaluate` | `readiness_evaluate` | `period:close` | `close_runs/{run_id}` |
| `close.evidence.attach` | `evidence_attach` | `period:close` | `close_runs/{run_id}` |
| `close.signoff.record` | `signoff_record` | `period:close` | `close_runs/{run_id}` |
| `close.period.commit` | `period_commit` | `period:close` | `fiscal_periods/{period_id}` |
| `close.period.reopen` | `period_reopen` | `period:reopen` + APPROVED binding | `fiscal_periods/{period_id}` |

Reads (`service::definition_get`, `service::definitions_list`,
`service::run_get`, `service::readiness_get`, `service::period_status`)
gate on `period:close` and read only `close_*` + `fiscal_periods`
tables.

Command-name constants live at `finance::close::types::command`.
`contract_version` = `types::CONTRACT_V1` (`1`).
`CommandTarget.expected_version` carries the definition `version` on
revise/transition and the run/period `expected_version` on
commit/reopen (the optimistic-concurrency protocol §5.4 — close takes
`FOR UPDATE` on the period row itself then asserts the caller's
expected row version before transitioning).

`close.period.reopen` is the only command routed through
`commands::uow` approval binding: the envelope's `approval_id` must
resolve to an APPROVED P10 approval whose `bound_digest` matches the
payload digest (`verify_binding` + `consume_binding` inside the same
transaction) — a reopen is never a bare capability check.

## 4. Effect registration

New `effect::` constants (`CLOSE_DEFINITION`, `CLOSE_RUN`,
`CLOSE_SNAPSHOT`, `CLOSE_SIGNOFF`, `CLOSE_EVIDENCE`, `CLOSE_PERIOD`,
`CLOSE_INVALIDATION`) emitted as command effects — register the strings
in the controller's effect-kind registry (same table as E06's `CONS_*`
kinds).

## 5. Capability/scope vocabulary

No new capability names — `entity:manage`, `period:close`,
`period:reopen` already exist in `authorization::roles::capability`
(`period:close|period:reopen` already grant `ledger:write` scope).
No api-client surface (no REST/GraphQL routes in this lane — the
controller wires handlers when the close API lands).

## 6. Period-state ownership note

Close does NOT introduce a parallel period state machine — it calls
`context::transition_period` (OPEN→SOFT_CLOSED→CLOSED) and
`context::reopen_period` (CLOSED→OPEN) inside the command's `uow`
transaction, ordered under the P07 lock contract: period row
`FOR UPDATE` → `lock_calendar_guard` → live re-evaluation → gates →
commit snapshot → transition → epoch bump. `LOCKED` remains terminal
(the kernel's own `PERIOD_CLOSED`-coded denial; the close lane never
unlocks).
