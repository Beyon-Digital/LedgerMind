# O02 — Evidence

Real-Postgres proofs in
`apps/core/tests-container/tests/finance_procurement.rs` (testcontainers,
`postgres:11-alpine` / PostgreSQL 11 — the tag `Postgres::default()` resolves
to in testcontainers-modules 0.12.1; Docker Engine 29.7.2; `SKIP_DOCKER_TESTS`
unset — nothing skipped). Every test drives the public service functions
through the real `uow::execute` — receipts, idempotency keys,
`SET LOCAL search_path`, capability gates — and asserts against raw SQL on
the `proc_*` + kernel tables. The DDL under test is byte-identical
`procurement::ddl::TENANT_DDL` to the proposed migration
`m20261003_0000ALLOCATE_create_finance_procurement`.

| Proof | What it shows |
|---|---|
| `golden_path_commitment_chain` | Full normative chain in typed commands with receipts: budget create → requisition create+submit → approval → RESERVED hold → `convert` → PO → submit → approval → COMMIT (sourced reservation released in the same tx) → partial `record_receipt` → ACCRUE → `mark_billed` → INVOICE → `mark_paid` → PAY. Line counters track each transition; the stage journal has exactly one row per move. |
| `po_approval_produces_zero_ledger_effect` | PO approval writes ONLY procurement rows — `count(book_journals) = 0` before and after `decide` APPROVE (§13.2 "PO is a commitment, not an expense"). Commitment lands as `proc_budgets.committed` + `proc_budget_events(COMMIT)`. |
| `racing_requisitions_cannot_both_commit` | Two requisitions under a `RaceGate` race on one hard-limit budget's remaining headroom: exactly one wins `AVAILABLE→RESERVED`; the loser gets a recorded `INSUFFICIENT_RESIDUAL` denial + parks `SUBMITTED` with a budget-shortfall WorkItem. No double-spend, reservation total never exceeds the limit. |
| `parked_requisition_retries_after_headroom_frees` | The parked requisition's `retry_reserve` after headroom frees (a RELEASE on the winning hold) reserves normally — parked state is explicit and recoverable, not lost. |
| `rejected_requisition_re_requests` | REJECT releases the reservation (RELEASE RESERVED→released counter) and a fresh submit re-requests approval with a new nonce/approval row — approval never double-binds. |
| `cancel_requisition_releases_reservation` | Cancelling an approved-but-unconverted requisition releases its full reserved hold; reservation counters return to pre-submit state. |
| `convert_then_approve_releases_reservation_once` | `convert` marks the requisition CONVERTED and hands the reservation to the PO; PO approval emits RELEASE(reserved total) + COMMIT(po total) in one commit — the handoff never double-counts reserved+committed, and converting twice is guarded. |
| `po_reject_releases_sourced_reservation` | Rejecting a sourced PO releases the carried reservation — budget returns to available, requisition's reservation is not stranded. |
| `standalone_po_commit_and_cancel` | A PO raised directly (no requisition) commits `AVAILABLE→COMMITTED` on approval; cancel before any receipt releases the full commitment. |
| `partial_receipt_and_bill_states_tracked` | Two partial receipts of 4-of-10 then 3-of-10 on one line: `received_qty` walks 0→4→7, `committed` drains in step, `accrued` grows; `mark_billed` for part of the accrued moves only that part to `invoiced`. Line-level explicit state, never residual recomputation. |
| `duplicate_receipt_dedupes_idempotent` | Same `(po, doc_kind, ref)` receipt resubmitted dedupes (`created=false`, same `receipt_id`, no second event, counters unchanged). |
| `receipt_ref_conflict_parks_workitem` | A different receipt amount under an already-used ref raises a conflict WorkItem instead of silently merging or corrupting counters. |
| `cancellation_releases_only_outstanding` | Cancel a partially received/billed PO: RELEASE touches only `ordered − net_received − cancelled` — the received/billed portion stays in ACCRUED/INVOICED; post-cancel `received_qty` is frozen and further receipt/cancel of the same portion denied. |
| `over_receipt_parks_then_decision` | Receipt beyond line tolerance lands `PENDING_TOLERANCE` with a decide WorkItem; APPROVE commits the excess `AVAILABLE→COMMITTED` (budget-checked) then ACCRUEs — COMMITTED never goes negative; counters land on the approved values. |
| `over_receipt_reject_discards` | REJECT on the tolerance decision discards the receipt — line counters + budget untouched, receipt row terminal `REJECTED`. |
| `return_unwinds_unbilled_only` | A goods RETURN reverses only the un-billed accrued portion (UNACCRUE), `received_qty`/`net_received` step down; attempting to return more than the un-billed remainder is denied — the billed share is never touched. |
| `service_acceptance_and_no_return` | Service receipts land as SERVICE_ACCEPTANCE doc_kind (no stock return path); a return against a service line is refused by doc-kind rules. |
| `mark_billed_dedupes_and_conflicts` | `mark_billed` under `proc_link_refs`(INVOICE ref): identical replay dedupes; a *different* amount under the same ref is a conflict (WorkItem), not a silent merge. Dedupe identity is checked before residual headroom so replays never fail on stale bounds. |
| `mark_paid_bounded_by_billed` | `mark_paid` under `proc_link_refs`(SETTLEMENT ref) bounded by `invoiced` residual; over-payment denied, exact replay dedupes. |
| `soft_budget_commits_over_limit` | A SOFT-limit budget commits over its limit — the policy boundary is enforced only for HARD budgets (single authority, two enforcement modes). |
| `unbudgeted_po_commits_nothing` | PO with no `budget_id` still runs the full lifecycle with zero budget events — procurement works without a budget authority attached, never fabricates one. |
| `same_key_replays_verbatim` | Same idempotency key + identical payload replays verbatim (`Execution::Replay`, identical receipt/business ids, zero new rows). |
| `capability_gates_writes` | A principal without `bill:draft` is denied on `requisition.create` / `po.create` / `receipt.record`; without `bill:approve` on `decide`. |
| `cross_entity_reads_nothing` | A second entity's POs/requisitions/receipts/budgets are invisible to the first entity's scoped reads — `entity_id` is part of every key and query. |
| `stage_journal_recomputes_row` | `proc_budgets` counters equal the fold of `proc_budget_events` rows (`from_stage`/`to_stage`/`amount`) — the journal is authoritative, counters are a cache. |
| `conversion_guards` | Convert denied unless requisition is APPROVED + unconsumed; PO `decide`/`cancel`/`record_receipt` denied on non-APPROVED states; all denials are recorded receipts, not crashes. |

## Suite results (2026-10-03, `devin/o02-procurement`)

- `cd apps/core && CARGO_INCREMENTAL=0 cargo test` — **196 passed / 0 failed /
  0 ignored** (10 targets; procurement is not yet wired into `finance/mod.rs`
  — registration request §1 — so this proves no regressions on the merged
  set).
- `docker info` — Server 29.7.2; `SKIP_DOCKER_TESTS` unset — nothing skipped.
- `CARGO_INCREMENTAL=0 cargo test --manifest-path tests-container/Cargo.toml
  --test finance_procurement -- --test-threads=1` — **26 passed / 0 failed /
  0 ignored** in 62.9s real-DB. (Re-run after the final lint pass —
  identical result.)
- `CARGO_INCREMENTAL=0 cargo clippy --all-targets -- -D warnings`
  (apps/core) — clean.
- `CARGO_INCREMENTAL=0 cargo clippy --manifest-path
  tests-container/Cargo.toml --all-targets -- -D warnings` — clean
  (compiles the module via the shim — the lint gate that covers
  `finance/procurement` pre-wiring).
- `cargo fmt -- --check` (apps/core) — clean; `finance_procurement.rs` clean
  under the tests-container fmt gate.

### Pre-existing drift flagged to controller (NOT in O02 paths)

`cargo fmt -- --check` on tests-container reports ~155 diffs in files owned
by other lanes (`tests/common/mod.rs`,
`tests/finance_harness/fixtures.rs`, `tests/finance_agent_grounding.rs`,
plus more) — all committed on `finance-os/integration` before this lane
branched; untouched by O02.

## Concurrency & safety model

- Lock order inside a command tx: authz fence → budget row `FOR UPDATE` →
  period guards → requisition/PO row `FOR UPDATE` → receipt/link-ref inserts.
  Sorted, never reordered (P07 contract).
- Budget stage journal (`proc_budget_events`) is append-only and the
  counters on `proc_budgets` are a fold of it — `remaining` is derived
  (`limit − reserved − committed − accrued − invoiced − paid`), never a
  stored overlapping sum.
- Every `Denied` outcome is a *recorded* receipt via
  `uow::recorded(OutcomeKind::Denied)` — handler-side writes (parked state,
  shortfall WorkItem, BUDGET_DENIED event) commit; nothing half-rolls back.
- `event_seq` is written on every aggregate INSERT and bumped on every event
  (incl. park/denial paths) — the `(parent_id, seq)` spine is gap-free.
- Money only via `render::format_money` / `NUMERIC(28,4)`; quantities via
  `Decimal`; no binary floats anywhere.
