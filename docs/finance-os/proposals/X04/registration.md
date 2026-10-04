# X04 registration — shared-surface needs

Worker lane `simulation` / resource `simulation-domain`. This lane
touched ONLY its allowed paths (`apps/core/src/finance/simulation/*`,
`apps/core/tests-container/tests/finance_simulation.rs`,
`docs/finance-os/proposals/X04/*`); the items below are the
shared-surface hooks the controller applies at integration.

## 1. Module wiring (controller-owned)

`apps/core/src/finance/mod.rs` — add one line (alphabetical, after
`settlements`, before `temporal`):

```rust
pub mod simulation;
```

(`pub mod finance;` in `apps/core/src/lib.rs` already exists — no
lib.rs change needed.)

Until that line lands, `finance::simulation` is not part of
`core_lib`'s public API. The container suite
(`tests-container/tests/finance_simulation.rs`) `#[path]`-includes the
module's leaf files and declares a `mod finance` shim (`pub use
core_lib::finance::{authorization, commands, context, evidence,
migration, posting, temporal, workflow};` plus `pub mod simulation`
mapped to the `#[path]`-included root), so `crate::`/`super::`
references inside the module resolve to the identical concrete types
the post-wiring build sees — the tested bytes are the same.

**Serde-free constraint:** the module deliberately uses no `serde`
derives — `tests-container` has `serde_json` but not `serde` in its
`[dependencies]`, and `tests-container/Cargo.toml` is outside every
lane's allowed paths. Spec structs, stored payloads, disclosure blocks,
and diff reports are hand-encoded via `serde_json::json!` +
`serde_json::from_str`. If wire-level `Serialize` is wanted at
integration, adding `serde` to `tests-container`'s deps unblocks
derives — nothing in the module depends on the absence.

## 2. Tenant migration (controller-owned allocation)

Proposed migration:
`docs/finance-os/proposals/X04/migrations/m2026MMDD_0000ALLOCATE_create_finance_simulation.{rs,sql}`
— the `.sql` is byte-identical to
`apps/core/src/finance/simulation/migrations/tenant.sql` (also
`include_str!`'d by `simulation::ddl::TENANT_DDL`, which is what the
container suite executes).

Controller steps:

1. Allocate the next tenant_template revision id
   (`next_unallocated: 000150` observed in
   `docs/finance-os/migrations.json` at branch-off — verify, don't
   assume). **Requested id: `m20261004_000150_create_finance_simulation`.**
2. Rename both files to `m<date>_<id>_create_finance_simulation.{rs,sql}`
   under `apps/core/migrations/tenant_template/src/`; update the
   `include_str!` filename to match.
3. Register `mod m<...>;` + the `Migration` impl in
   `tenant_template/src/lib.rs` (controller-owned) and bump
   `docs/finance-os/migrations.json` head + `baseline.json` tenant head.
4. `schema_diff` fold-in: the following objects enter the tenant golden
   set at that fold — the lane cannot edit the golden fixtures or
   `tests-container/tests/schema_diff.rs`.

Tables created in the tenant schema (names unqualified —
`search_path`-scoped):

- `simulation_scenarios` — scenario headers: `scenario_id` PK,
  `entity_id` FK → `legal_entity_profile`, `book_id` FK → `books`,
  `manifest_id` FK → `temporal_snapshot_manifests`, `label`, `status`
  CHECK (`OPEN`/`PROMOTED`/`ABANDONED`), `assumptions` JSONB,
  `limits` JSONB, `source_cutoff` JSONB (pinned heads/cutoff/policy
  snapshot), `disclosure` CHECK `=
  'HYPOTHETICAL_SCENARIO_NOT_BOOKED'`, `baseline_materialized`,
  `baseline_line_count` BIGINT, `row_version` BIGINT.
- `simulation_journal_batches` — hypothetical batch headers:
  `batch_id` PK, UNIQUE `(scenario_id, ordinal)`, `journal_payload`
  JSONB (original posting payload), `total_debits`/`total_credits`
  `NUMERIC(28,4)`, `status` CHECK
  (`HYPOTHETICAL`/`PROMOTED`), `disclosure`, `row_version`.
- `simulation_journal_lines` — validated hypothetical lines: `line_id`
  PK, FK → `simulation_journal_batches` + `chart_of_accounts`, UNIQUE
  `(batch_id, ordinal)`, `debit_amount`/`credit_amount`/
  `functional_debit`/`functional_credit` `NUMERIC(28,4)`,
  `dimension_set_id` FK → `dimension_sets`, `tax_snapshot` JSONB.
- `simulation_baseline_lines` — pinned-baseline copies: `baseline_id`
  PK, provenance columns (`source_journal_id`, `source_line_id`,
  `source_head_seq` BIGINT, `source_accounting_date`), UNIQUE
  `(scenario_id, source_line_id)`.
- `simulation_runs` — run artifacts: `run_id` PK, UNIQUE
  `(scenario_id, run_seq)`, `status` CHECK
  (`COMPLETED`/`PARKED`), `parked_reason`, `limits_snapshot` JSONB,
  `baseline_line_count`/`hypothetical_line_count`/`batch_count` BIGINT,
  `statement_timeout_ms` BIGINT.
- `simulation_diff_reports` — diff folds: `report_id` PK, UNIQUE
  `run_id` (one report per run), `report` JSONB.
- `simulation_proposals` — promotion ledger: `proposal_id` PK, FK →
  `simulation_journal_batches` + `approvals`, UNIQUE
  `(batch_id, bound_digest)` (idempotent replay guard).

Indexes + functions + triggers:

- `idx_simulation_*` lookup indexes declared in `tenant.sql`
  (per-scenario and per-batch access paths).
- Function `simulation_authoritative_write_guard()` + trigger
  `simulation_no_authoritative_write` BEFORE INSERT/UPDATE/DELETE on:
  `events`, `projected_ledger_entries`, `book_journals`,
  `book_journal_lines`, `book_heads`, `books`, `fiscal_years`,
  `fiscal_periods`, `book_calendar_guard`, `chart_of_accounts`
  (10 authoritative surfaces). The guard raises
  `simulation_no_authoritative_write:<table>` iff
  `current_setting('app.simulation_run', true) = 'on'` — inert on
  every non-simulation transaction.
- Function `simulation_append_only()` + triggers
  `simulation_no_update` / `simulation_no_delete` on the five immutable
  artifact tables (`simulation_journal_lines`,
  `simulation_baseline_lines`, `simulation_runs`,
  `simulation_diff_reports`, `simulation_proposals`), raising
  `append_only_violation:<table>`.

All DDL is idempotent (`IF NOT EXISTS` tables/indexes, `CREATE OR
REPLACE` functions, `DROP TRIGGER IF EXISTS` before create). No
`CREATE INDEX CONCURRENTLY`.

No catalog-side migration is proposed (simulation artifacts are
per-tenant only; the `global_catalog` id `000005` is not needed).

## 3. API surface — what the entrypoints call

`service.rs` exposes one public function per operation. Every write
rides the P06 UoW (`command_receipts`/`command_effects`/
`command_audit` + the scenario-state row in one tenant transaction);
every read re-opens the tenant conn inside
`routing::with_tenant_connection`, pins `REPEATABLE READ, READ ONLY`
(`sme::snapshot::pin_read_snapshot`), then `verify_execution_binding`.
Writes additionally `SET LOCAL app.simulation_run = 'on'` — arming the
storage-layer guard triggers so any authoritative-table write inside
the transaction aborts it — and `SET LOCAL statement_timeout` from the
scenario's resource limits.

| Operation (`receipt.operation`) | Wrapper | Capability | Contract |
|---|---|---|---|
| `simulation.scenario.open` | `service::open_scenario` | `report:export` | loads pinned X03 manifest (entity-scoped); `FORBIDDEN` if the pinned book set excludes the target book or heads lack the book; inserts `OPEN` scenario with disclosure + limits + `source_cutoff` snapshot |
| `simulation.journal.post` | `service::post_journal` | `report:export` | `FOR UPDATE` scenario lock; `CONFLICT` unless `OPEN`; book match; reuses P07 `plan::decode` + account/dimension resolution; writes ONLY `simulation_journal_*` |
| `simulation.scenario.run` | `service::run_scenario` | `report:export` | materializes the pinned baseline under `head_seq <= recorded_heads[book]` + `accounting_date` window (cap-checked → `PARKED`), enforces hypothetical/batch caps (→ `PARKED`), folds the per-account diff report, records run + report |
| `simulation.scenario.apply` | `service::apply_scenario` | `journal:post` | replans promotion for every `HYPOTHETICAL` batch: `workflow::approval::request` per plan (operation `journal.post`, bound digest over the identical payload the real poster would consume), `simulation_proposals` ledger rows, batch → `PROMOTED`, scenario → `PROMOTED`; `approver_spec`/`ttl_secs`/`request_nonce` required |
| `simulation.scenario.get` / `.list` | `service::get_scenario` / `list_scenarios` | `audit:read` | entity-scoped, absent → `RESOURCE_NOT_FOUND` |
| `simulation.batches.list` | `service::list_batches` | `audit:read` | scenario-scoped, ordered |
| `simulation.runs.list` / `simulation.diff.get` | `service::list_runs` / `get_diff_report` | `audit:read` | scenario-scoped |
| `simulation.proposals.list` | `service::list_proposals` | `audit:read` | scenario-scoped |

## 4. Vocabulary + conventions other lanes consume

- **`SimulationContext` is a one-way downgrade** — constructed ONLY by
  `SimulationContext::derive(&ResolvedExecutionContext)`; carries
  entity/tenant/book/principal/correlation but no route, claims, or
  capabilities. No path from it constructs a
  `ResolvedExecutionContext`, opens a routing target, or reaches a
  provider/payment adapter (handoff §15.4 isolation leg 1: types).
- **`app.simulation_run` is the storage fence** (isolation leg 3):
  every simulation write tx sets it `'on'` via `SET LOCAL`; guard
  triggers on the 10 authoritative surfaces abort the tx. Service
  registration (leg 2) is structural: `service::post_journal` etc.
  accept `&SimulationContext`-driven state and real UoW envelopes —
  the scenario write path cannot mint authoritative effects.
- **The pinned baseline is a copy under the manifest pin**, not a live
  view: `head_seq <= recorded_heads[book] AND accounting_date <=
  cutoff AND (window_from IS NULL OR accounting_date > window_from)`
  — identical predicate shape to X03's manifest-pinned reads.
- **Promotion emits `journal.post` proposals only**: the bound digest
  is `digest::payload_digest` over `PayloadView{command_type:
  "journal.post", contract_version: 1, book_id: Some, payload:
  batch.journal_payload}` — the same fields the real journal-post
  command consumes, so the reviewed proposal can be handed to the real
  poster verbatim. No `simulation_*` row ever joins a production
  projection.
- **Disclosure is non-removable**: `disclosure` column CHECK
  `= 'HYPOTHETICAL_SCENARIO_NOT_BOOKED'`; every read/write result JSON
  carries `disclosure`, `assumptions`, `source_cutoff`.
- **Resource limits are a defect surface, not a hint**:
  `SimulationLimits` validated `1..=CEILING` on open; run parks
  (`PARKED` + `parked_reason`) instead of exceeding row caps;
  `statement_timeout` armed from `max_statement_ms`.

## 5. Out-of-lane items — none requested

No router/REST entrypoint wiring is requested in this PR: the module
is an isolated experimental boundary (handoff §15.4 — "stays isolated
until isolation/resource/no-side-effect tests pass"; §25 — "NOT a
prerequisite for SME release"). The container suite proves the service
surface end-to-end on real Postgres; perimeter exposure is a separate
controller decision once the boundary holds.
