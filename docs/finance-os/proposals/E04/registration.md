# E04 — Registration requests (controller-owned surface)

Everything below lands in `controller_owned_paths`; nothing else in the lane
touches those files. The module compiles standalone today via the
`#[path]`-include shim inside
`apps/core/tests-container/tests/finance_revenue.rs` — identical bytes to the
post-wiring build (`super::` resolves under `revenue`, `crate::` through the
test's shim tree; `crate::finance::revenue::*` maps the included module onto
itself exactly as `pub mod revenue` will).

## 1. `apps/core/src/finance/mod.rs`

```rust
pub mod revenue;
```

(next to the other `pub mod` declarations — the module's own `mod.rs`
carries the doc-comment; public surface is
`finance::revenue::{RevenueError, types::* spec rows, ddl::TENANT_DDL,
service::* commands}`).

## 2. `apps/core/migrations/tenant_template/` — allocate + register

Request: **tenant_template `000144`** (integration head is `000143` —
`m20261003_000143_create_finance_controls`; controller has final allocation
authority). Migration package
`docs/finance-os/proposals/E04/migrations/m20261003_0000ALLOCATE_create_finance_revenue.{rs,sql}`
— the `.sql` is byte-identical to
`apps/core/src/finance/revenue/migrations/tenant.sql` (which
`finance::revenue::ddl::TENANT_DDL` `include_str!`s). DDL is idempotent
(`CREATE TABLE IF NOT EXISTS`, `CREATE OR REPLACE FUNCTION`,
`DROP TRIGGER IF EXISTS` + `CREATE TRIGGER`,
`CREATE INDEX IF NOT EXISTS`); VARCHAR+CHECK vocabulary — no new enum types,
no DO-block enums, no `CREATE INDEX CONCURRENTLY`. Guard conventions follow
C02/O05: `row_version` +1 CAS + frozen origin/schedule facts on
`rev_contracts` / `rev_contract_versions` / `rev_obligations` /
`rev_billing_events` / `rev_recognition_occurrences` (each guard also
constrains the lifecycle/status transition graph — e.g. `RECOGNIZED`
requires journal+posted facts); `rev_contract_events` and
`rev_credit_events` are strictly append-only (`UPDATE OR DELETE` raises).
Dedupe identity is structural:
`UNIQUE(contract_version_id, obligation_id, period_start, occurrence_kind)`
on recognition occurrences (retry/replay converges on the same row) plus a
partial unique index allowing at most one contract-level `CATCHUP`
occurrence per version.

In `apps/core/migrations/tenant_template/src/lib.rs` add, next to the
`m20261003_000143_create_finance_controls` registration:

```rust
mod m20261003_000144_create_finance_revenue;
// inside Migrator::migrations():
Box::new(m20261003_000144_create_finance_revenue::Migration),
```

No `global_catalog` migration — the lane ships no global-catalog DDL.

## 3. Tables owned (tenant schema)

`rev_contracts`, `rev_contract_versions`, `rev_obligations`,
`rev_billing_events`, `rev_credit_events`, `rev_recognition_occurrences`,
`rev_contract_events`. All `rev_`-prefixed — no collision with any existing
tenant table. If `tests-container/tests/schema_diff.rs` asserts a table
allow-list, add the seven names; the tables are additive and change no
existing column, index, or trigger.

## 4. Job handler registration — `apps/core`'s jobs `Registry`

Billing/recognition execution rides the P08 leased-jobs substrate
(`jobs::queue::enqueue` from inside the scan command's tx; dedupe keys
`rev-billing-exec:{billing_event_id}` /
`rev-recognition-exec:{occurrence_id}`). Register wherever the controller
builds the worker `Registry` (same place O05 registers):

```rust
finance::revenue::service::register_jobs(&mut registry, resolved_ctx);
```

where `resolved_ctx` is the `ResolvedExecutionContext` the worker resolves
per entity/book (signature mirrors O05:
`(&mut jobs::worker::Registry, ResolvedExecutionContext)`). It registers:

- `revenue.billing.execute` (handler_version 1) → `BillingExecuteHandler`
- `revenue.recognition.execute` (handler_version 1) →
  `RecognitionExecuteHandler`

Both handlers fabricate a deterministic `CommandEnvelope` +
`command_slot(&job.job_id, "<kind>-execute")` invocation so a re-claimed
job converges on the same command/dedupe identity (O05's fabricated-
invocation pattern). Failure mapping: `RETRYABLE_CONFLICT` /
`DEPENDENCY_UNAVAILABLE` → `FailureClass::Retryable`; everything else →
`Permanent`.

## 5. Periodic driver — `revenue.schedule.scan`

The scan is a **typed command** (`revenue.schedule.scan`,
`{kind: "BILLING"|"RECOGNITION"|"ALL", as_of, enqueue}`, capability-gated
`invoice:issue`/`journal:adjust` per kind) — it only enqueues due work;
execution is the registered job handlers above. Whatever periodic driver
the controller uses for the other lanes' schedule ticks should invoke it
per book (or per contract). It is idempotent: re-scans dedupe on the
structural job keys, and a `enqueue:false` dry-run reports due counts for
reconciliation review.

The worker runs it once per workspace day under its DATA_ENTRY membership.
Due entries of an active contract then post on their scheduled dates with no
further approval, overdue ones included. An entry whose period is not open, or
whose fiscal year is not set up, is refused: its job goes to `dead_letters`, the
entry stays PENDING, and later scans do not queue it again. A person posts it
with `revenue.billing.execute` or `revenue.recognition.execute` on an open date.

## 6. No other shared-surface needs

- No root-router / `ledger/command.rs` / `db/routing.rs` changes: every
  write goes through the existing `uow::execute` typed-command path with
  `command_name` values under `revenue.*` (see contract-impact.md);
  journal-posting commands declare a `posting` scope so the UoW takes the
  P07 period guards in the documented lock order.
- Read-only uses of existing lane surfaces: `posting::rows::get_journal`
  (P07) to echo real journal facts on deduped billing/recognition replays;
  `jobs::queue`/`worker` (P08); `commands::{uow,envelope}` (P06);
  `authorization` capabilities (§8.1). No changes requested of any of
  them.
- No api-client exports, no CI changes, no Copilot registry entries, no
  inferred policy surfaces.

## Serde note

Like C02/O05, this module is deliberately serde-free: every persisted JSON
value is built with `serde_json::json!` literals and every read decodes
explicitly (the `#[path]`-include test crate has no `serde` derive).
Types derive only `Debug, Clone`.
