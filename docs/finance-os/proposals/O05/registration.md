# O05 — Registration requests (controller-owned surface)

Everything below lands in `controller_owned_paths`; nothing else in the lane
touches those files. The module compiles standalone today via the
`#[path]`-include shim inside
`apps/core/tests-container/tests/finance_projects.rs` — identical bytes to
the post-wiring build (`super::` resolves under `projects`, `crate::`
through the test's shim tree).

## 1. `apps/core/src/finance/mod.rs`

```rust
pub mod projects;
```

(alphabetically between `posting`/`procurement` — the module's own `mod.rs`
carries the doc-comment.)

## 2. `apps/core/migrations/tenant_template/` — register migration `000137`

Allocate id **tenant_template `000137`** (the task message quoted `000134`,
but procurement landed `000136` — `000137` is the actual next free at this
writing; controller has final allocation authority). Migration package
`docs/finance-os/proposals/O05/migrations/m20261003_0000ALLOCATE_create_finance_projects.{rs,sql}`
— the `.sql` is byte-identical to
`apps/core/src/finance/projects/migrations/tenant.sql` (which
`finance::projects::ddl::TENANT_DDL` `include_str!`s). DDL is idempotent
(`IF NOT EXISTS` on all 23 tables, `CREATE OR REPLACE FUNCTION`, `DROP TRIGGER
IF EXISTS` + `CREATE TRIGGER`); VARCHAR+CHECK vocab, no new enum types, no
`CREATE INDEX CONCURRENTLY`. Six `BEFORE UPDATE` lifecycle-guard triggers
(`proj_projects`, `proj_budgets`, `proj_commitments`, `proj_time_entries`,
`proj_recur_templates`, `proj_recur_occurrences`) plus four
`UPDATE OR DELETE` append-only event-spine triggers
(`proj_project_events`, `proj_budget_events`, `proj_commitment_events`,
`proj_recur_events`), same conventions as C02/O02. The occurrence guard also
enforces write-once generated columns (`GENERATED` rows are immutable
history).

In `apps/core/migrations/tenant_template/src/lib.rs` add, next to the
`m20261003_000136_create_finance_procurement` registration:

```rust
mod m20261003_000137_create_finance_projects;
// inside Migrator::migrations():
Box::new(m20261003_000137_create_finance_projects::Migration),
```

No `global_catalog` migration is needed — the lane ships no global-catalog
DDL. (The task note mentioned `000005` as a free global id; nothing in O05
requires it.)

## 3. Tables owned (tenant schema)

`proj_cost_centers`, `proj_projects`, `proj_project_events`, `proj_budgets`,
`proj_budget_events`, `proj_commitments`, `proj_commitment_events`,
`proj_time_entries`, `proj_cost_entries`, `proj_rate_profiles`,
`proj_rate_versions`, `proj_rate_version_lines`, `proj_milestones`,
`proj_recur_templates`, `proj_recur_template_versions`,
`proj_recur_occurrences`, `proj_recur_usage`, `proj_recur_events`,
`proj_wip_policies`, `proj_wip_evaluations`, `proj_allocation_drivers`,
`proj_allocations`, `proj_allocation_lines`. All `proj_`-prefixed — no
collision with any existing tenant table.

## 4. Job handler registration — `apps/core`'s jobs `Registry`

The recurring-generation worker rides the P08 leased-jobs substrate. One
handler must be registered wherever the controller builds the job
`Registry` for the runtime (the same place the other lanes' handlers are
registered):

```rust
finance::projects::service::register_jobs(&mut registry, resolved_ctx);
```

where `resolved_ctx` is the `ResolvedExecutionContext` the worker resolves
per entity/book (same ctx the controller's job runner already binds — see
`service::register_jobs` signature: `(&mut jobs::worker::Registry,
&ResolvedExecutionContext)`). It registers:

- `projects.recurring.generate` (handler_version 1) →
  `RecurringGenerateHandler` — dedupe_key
  `projects-recur-gen:{template_id}:{occurrence_key}`.

If the controller prefers static registration over per-entity ctx, the
handler can also be constructed with a late-bound ctx — flag it and the
lane will adjust `RecurringGenerateHandler` to resolve ctx inside
`handle()` from `job.entity_id` instead.

## 5. No other shared-surface needs

- No root-router / `ledger/command.rs` / `db/routing.rs` changes: every
  write goes through the existing `uow::execute` typed-command path with
  `command_name` values under `projects.*` (see contract-impact.md).
- No api-client exports, no CI changes, no Copilot registry entries.
- The recurring lane *reads* `commercial_headers_v2` (C02) for the P&L
  posted bucket and *writes* drafts through
  `commercial::documents::drafts::create_draft` — both are existing
  lane-owned surfaces used at their public fn boundaries; no schema or
  service changes requested of C02.
- `dimension_definitions`/`dimension_values` rows are created by
  `projects::create` (`PROJECT:{code}`) through P04's public
  `dimensions::create_dimension`/`create_dimension_value` — no P04 changes.

## Serde note

Like C02, this module is deliberately serde-free: every persisted JSON
value is built with `serde_json::json!` literals and every read decodes
explicitly (the `#[path]`-include test crate has no `serde` derive
available). Types derive only `Debug, Clone`.
