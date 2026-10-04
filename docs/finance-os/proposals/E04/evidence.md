# E04 — Evidence

Lane: `revenue` (`devin/e04-revenue` off `finance-os/integration`).
Module: `apps/core/src/finance/revenue/` (14 files) + container suite
`apps/core/tests-container/tests/finance_revenue.rs` (14 tests, real
Postgres via testcontainers — no skips, no Docker-unavailable fallback
taken: `docker info` OK).

## Gate results (one cargo process at a time, `CARGO_INCREMENTAL=0`, shared `target/` preserved)

| Gate | Command | Result |
|---|---|---|
| fmt | `cd apps/core && cargo fmt --check` | clean (0 diffs; module files also `rustfmt --edition 2021 --check`-clean standalone since the subtree isn't wired into `finance/mod.rs` yet) |
| unit | `cd apps/core && cargo test` | **196 passed / 0 failed / 0 ignored** (126 lib + 25 context_values + 7 document_math + 27 match_math + 5 properties + 1 receivables_shim + 2 golden_parity + 3 workspaces + 0 doc) |
| container | `cargo test --manifest-path tests-container/Cargo.toml` | **499 passed / 0 failed / 0 ignored** across 53 test binaries — every lane's suite green including `finance_revenue` |
| lane suite | `cargo test --manifest-path tests-container/Cargo.toml --test finance_revenue` | **14 passed / 0 failed / 0 ignored** (7.45s, real DB) |
| clippy | `cargo clippy --all-targets -- -D warnings` | clean |
| clippy | `cargo clippy --manifest-path tests-container/Cargo.toml --all-targets -- -D warnings` | clean |

## §14.4 / §25 acceptance → test mapping (tests written failing-first)

| Requirement | Test(s) |
|---|---|
| Billing ≠ recognition | `annual_invoice_defers_revenue` (12-period annual bill posts full Dr AR/Cr deferral once; P&L accrues monthly), `billing_and_recognition_are_independent` (recognition runs on PENDING occurrences with no billing executed; billing without recognition and vice versa) |
| Bounded first profile | `unbounded_profile_reports_unavailable` (unreviewed profile string → `unreviewed_profile` FeatureUnavailable at create; only `STRAIGHT_LINE_MONTHLY` materializes) |
| Idempotent recognition occurrence | `recognition_occurrence_idempotent` (execute×2 → one journal; dedupe echoes real `head_seq`/`source_event_id` via `posting::rows::get_journal`), `racing_recognition_converges` (`tokio::join!` two executors → exactly 1 posting, both receipts converge) |
| Reconciliation | `position_reconciles_at_every_step` (`reconciles` + `recognized+deferred==billed ≤ price` asserted after every lifecycle step) |
| Modification = new version | `modification_writes_new_version` (v2 `PROSPECTIVE`, v1 schedules SUPERSEDED, head monotonic), `modification_cumulative_catchup` (contract-level `CATCHUP` occurrence, elapsed-fraction targets; negative delta refused) |
| Credits bounded by deferred position | `credit_bounded_by_deferred_position` (credit ≤ billed−recognized; append-only `rev_credit_events`) |
| Capability gates | `capability_gates_hold` (DATA_ENTRY lacks `policy:manage`/`invoice:issue`; auditor `report:export`-only for position) |
| Posting/order guards | `posting_before_schedule_refused`, `inactive_account_refused` (chart '9999' inactive), scan `scan_enqueues_due_jobs_idempotently` (scan×2 → 0 new jobs; claims + executes both handlers inside a scoped tx), `contract_events_append_only` (UPDATE/DELETE on the event spine raises) |

## Invariants proven

- Money: `NUMERIC(28,4)` columns, `::numeric` binds on every write,
  `render::format_money`-compatible decimal strings; `Decimal` throughout —
  zero binary float.
- Structural idempotency:
  `UNIQUE(contract_version_id, obligation_id, period_start,
  occurrence_kind)` on `rev_recognition_occurrences`; job dedupe keys
  `rev-billing-exec:{id}` / `rev-recognition-exec:{id}`; enqueue-level
  `EnqueueOutcome.deduplicated` honored.
- Lock order: journal-posting commands declare `posting` scope → UoW takes
  P07 period guards before handler; contract head locks follow the P07
  contract (FOR UPDATE on `rev_contracts` before schedule mutation).
- Append-only spines: `rev_contract_events`, `rev_credit_events`
  (`UPDATE OR DELETE` trigger raises); schedule facts write-once via guard
  triggers; lifecycle transitions constrained in SQL.

## Wiring lines needed (controller)

1. `pub mod revenue;` in `apps/core/src/finance/mod.rs`.
2. `finance::revenue::service::register_jobs(&mut registry, resolved_ctx)`
   where the worker `jobs::Registry` is built — registers
   `revenue.billing.execute` v1 + `revenue.recognition.execute` v1.
3. Periodic driver invokes typed command `revenue.schedule.scan`
   (`{kind:"ALL", as_of, enqueue:true}`) per book/contract — idempotent.
4. `tests-container/tests/schema_diff.rs` table allow-list fold-in (if it
   diffs): the seven `rev_*` tables.

## Migration ids requested

- **tenant_template `000144`** — `create_finance_revenue`
  (`docs/finance-os/proposals/E04/migrations/m20261003_0000ALLOCATE_create_finance_revenue.{rs,sql}`;
  sql byte-identical to `apps/core/src/finance/revenue/migrations/tenant.sql`).
- global_catalog: none.
