# O04 — Evidence

Procurement/stock/bill two-way + three-way matching (worker lane
`operations-integration`, resource `procure-to-pay-integration`).

## Surfaces

| Surface | Path |
|---|---|
| Matching adapters | `apps/core/src/finance/procurement/matching/` (`mod`, `types`, `digest`, `ddl`, `policy`, `rows`, `rowutil`, `matcher`, `stock`, `service`, `tieout`) |
| Container suite | `apps/core/tests-container/tests/finance_procure_to_pay.rs` |
| Migration proposal | `migrations/m20261003_0000ALLOCATE_create_finance_procurement_matching.{rs,sql}` (requests id `000139`; canonical SQL byte-identical to `apps/core/src/finance/procurement/matching/migrations/tenant.sql`, verified with `cmp`) |

Commands (P06 dispatch verbs → handlers, wired in `service.rs`):
`match.policy.set`, `match.apply`, `match.decide`, `match.stock_receive`,
`match.tie_out` — all capability-gated (`procurement.write`, `procurement.approve`
on decide), idempotent on `command_key`, and dispatched through
`ResolvedExecutionContext` + `with_tenant_tx`.

## Gate runs (one cargo process at a time, `CARGO_INCREMENTAL=0`)

| Gate | Result |
|---|---|
| `cd apps/core && CARGO_INCREMENTAL=0 cargo test` | **195 passed / 0 failed / 0 ignored** (10 binaries) |
| `CARGO_INCREMENTAL=0 cargo test --manifest-path tests-container/Cargo.toml` | **442 passed / 0 failed / 0 ignored** (real Postgres via testcontainers; includes the 14 tests below) |
| `cargo clippy --all-targets -- -D warnings` | clean |
| `cargo clippy --manifest-path tests-container/Cargo.toml --all-targets -- -D warnings` | clean |
| `cargo fmt --check` | zero diffs in O04 paths (pre-existing diffs in other lanes' files — `finance/books/*`, `finance_agent_grounding.rs` — untouched, outside allowed paths) |

Run on 2026-10-03 against `finance-os/integration` @ `31272ff` +
O04 changes on `devin/o04-matching`. Docker-backed — no suite skipped.

## Test proofs (14, all on a real DB)

| Test | Acceptance criterion proven |
|---|---|
| `two_way_match_consumes_received_quantity` | PO↔bill bind; bill funds posted received qty; consumptions + `mark_billed` land |
| `three_way_binds_explicit_receipt_lines` | Bill line binds its PO line *and* the named receipt lines only |
| `same_receipt_not_billed_twice_beyond_qty` | Second apply over consumed qty denied `billable_exceeded` — no double-billing |
| `partial_bills_consume_partial_quantity` | Partial declared qty consumes partial matched qty; remainder stays billable |
| `inside_tolerance_audited_pass` | Variance ≤ policy tolerance → APPLIED with variance recorded on match lines (audit, not silent) |
| `outside_price_tolerance_parks_then_approves` | Breach → PENDING_TOLERANCE + required WorkItem; decide-approve then funds |
| `outside_tolerance_reject_is_terminal` | Reject → match REJECTED, no consumption, WorkItem RESOLVED, retry denied |
| `over_receipt_breach_frees_only_after_approval` | Receipt over tolerance funds nothing until O02's own receipt decision approves it |
| `return_reduces_billable_remainder` | Posted return shrinks `net_received − billed_qty`; next bill capped at the remainder |
| `receive_stock_folds_goods_and_binds_source` | Receipt→inventory fold (DR 1300 / CR GRNI), `source_line_id` binding; re-drive converges (same movement id, no second row) |
| `inventory_ap_tie_out_agrees` | C08 surface: accrued receipt value − billed basis = expected GRNI == GL balance on the GRNI control account |
| `racing_bills_never_double_consume` | Two concurrent applies on the same receipt under keys `race-a`/`race-b`: exactly one funds; loser gets `billable_exceeded` (sorted `FOR UPDATE` barrier) |
| `apply_replay_converges_without_double_consume` | Same command_key replays the recorded outcome — no second consumption |
| `apply_denies_foreign_and_terminal_bills` | Cross-entity PO/bill and already-terminal bills denied |

## Non-obvious invariants established

- **Authoritative billable bound** = O02 `net_received() − billed_qty`
  (`PoLineView::billable()`), *not* `billing_state` — O02 recomputes
  `billing_state` only inside `mark_billed`, so it lags receipt-side
  changes and `FULL → PARTIAL` moves are rejected by its own guard.
  Matching never gates on `billing_state`; it caps per-line availability
  at `billable()` (partial funding) or denies `billable_exceeded`
  (explicit ask beyond it), both under PO-line `FOR UPDATE` locks.
- **Lock ordering** (P07): bill row → sorted PO ids → all PO lines,
  `FOR UPDATE` in that order, before any availability arithmetic.
- **Parked applies** store `proposed_allocations`; decide-approve
  re-derives funding under fresh locks with the same `billable()` caps —
  a receipt that changed while parked can reduce what finally funds.
- **WorkItem protocol**: `procurement.match_tolerance` items are
  `required` and resolved only via claim → `IN_PROGRESS` → `RESOLVED`
  (worker `match-decide`), carrying the `resolution` text — OPEN→RESOLVED
  is an illegal transition in P10.
- **Write-once + versioned**: `proc_match_links` guard — origin facts
  immutable, status only `PENDING_TOLERANCE → APPLIED|REJECTED`,
  `row_version` advances exactly +1 per UPDATE, `event_seq` monotonic.
- **Stock fold idempotence**: movement lookup by
  `digest::source_line_identity(source_document_id, ordinal)` before
  `movements::receipt`; a re-driven `match.stock_receive` returns the
  existing movement ids.

## Wiring needed at integration (in `registration.md`)

- `pub mod matching;` in `apps/core/src/finance/procurement/mod.rs`
  (one line — matching files reference `super::super::{billing,error,types}`)
- Migration id **000139** for
  `m20261003_0000ALLOCATE_create_finance_procurement_matching` (controller
  allocates; register it in `docs/finance-os/migrations.json` and the
  tenant_template migrator at allocation time).

## Deferred by design

- No `match.unbill`/reversal command — O02 owns billed_qty rollback; the
  match ledger is append-only once APPLIED (reject before apply or
  handle via a future credit-note lane).
- Tolerance WorkItems park at the bill level; partial line-level
  approval (approve some lines, reject others) is not modeled — decide
  is all-or-nothing per match.
