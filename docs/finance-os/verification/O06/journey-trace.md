# O06 — Operational finance journey trace

Gate reviewer: `integration-review` lane. This trace walks the three §13
operational journeys end-to-end through the *merged* code on
`finance-os/integration` (`f889721dabec412dd10ad410fa5f28e31ff5b905`),
citing the exact `file:test` that proves each link. Every test cited here
was **read, not just name-matched** — key assertions are quoted per link.
Tests live under `apps/core/tests-container/tests/` (Docker-backed, real
`postgres:11-alpine`) unless a `src/` path is named for code inspection.

Legend: **PROVEN** = a real test asserts the link on durable rows;
**COVERED-BY-COMPOSITION** = no single test exercises the literal seam,
but the same code path is proven on identical row types by other lanes
(thin seam, flagged per G02 precedent, not silently passed);
**GAP** = no test covers the link (a finding).

## Journey A — Expense: claim → approval policy → exactly-one payable → payment + recon → rejected claim zero-effect

### A-1. Claim submitted (O01) — PROVEN

- `finance_expenses.rs::approved_claim_posts_exactly_one_payable` — the
  full happy path drives typed commands with receipts:
  `register` (`r-ok`, claim EXP-1001) → `submit` (`s-ok`) → `approve`
  (`a-ok`) → `post` (`p-ok`). The post issues the reimbursable BILL
  through C02 `docs::issue_document` with the frozen BILL-2026-* series.
- `finance_expenses.rs::rejected_claim_never_touches_the_ledger` —
  register → submit → `decide` REJECT produces
  `d["approval_state"] == "REJECTED"` and
  `d["claim"]["lifecycle"] == "REJECTED"`.

### A-2. Approval policy evaluation (P10/O01) — PROVEN

- `finance_expenses.rs::policy_deny_is_recorded_and_never_posts` —
  a 60000.0000 charter line trips the DENY rule at submit:
  `denied(&exec, "policy_denied")`; committed evidence asserts
  `lifecycle|policy_outcome == "DRAFT|DENY"` on `expense_claims`,
  exactly 1 `policy_decisions` row
  (`command_type='expenses.claim.post' AND outcome='DENY'`), 1
  `POLICY_DENIED` event, and **0** `approvals` rows for
  `expenses.claim.post` — the denied claim binds nothing. A post against
  it is denied `APPROVAL_REQUIRED`. This is a recorded denial trail, not
  a silent rejection.
- `finance_expenses.rs::approved_claim_posts_exactly_one_payable` —
  the ALLOW path binds a real P10 approval (REQUESTED→APPROVED via
  `workflow::decide_approval`) that the post consumes.

### A-3. Exactly-one reimbursement payable (O01) — PROVEN

- `finance_expenses.rs::approved_claim_posts_exactly_one_payable` —
  asserts exactly one `ap_open_items` row at `150.0000` OPEN; a replayed
  post dedupes onto the same payable (no second row); a conflicting
  replay surfaces a `ref_conflict` WorkItem rather than silently
  merging.
- `finance_expenses.rs::concurrent_posts_commit_single_payable` —
  `RaceGate::new(3)` barrier releases three `service::post_claim` calls
  simultaneously (barrier-driven, not sleep-driven); result tally:
  `ok == 1`, `denied_posts == 2` with only expected codes
  (`APPROVAL_REQUIRED|FORBIDDEN|VERSION_CONFLICT|RETRYABLE_CONFLICT|IDEMPOTENCY_CONFLICT`),
  `count ap_open_items lifecycle != 'CLOSED' == 1`. Exactly one payable
  materializes under race.
- `finance_expenses.rs::personal_and_card_paid_lines_split` — the two
  reimbursable lanes produce two payables (employee 100.0000, card
  clearing 200.0000) to different parties; `sync_claim` FULL, card line
  CLEARED.
- `finance_expenses.rs::duplicate_receipt_flags_review_workitem` —
  same checksum on two claims: second claim `duplicate_state ==
  "SUSPECT"`, `suspect_of_claim_ids` points at the first claim, 1
  `expenses.receipt_duplicate` required WorkItem, 1 `DUPLICATE_FLAGGED`
  event; the SUSPECT claim can submit/approve but post is denied
  `FORBIDDEN:duplicate_review_pending` until `resolve_duplicate_claim`
  OVERRIDDEN resolves the WorkItem.

### A-4. Payment + bank reconciliation round-trip (C05/K-lane) — COVERED-BY-COMPOSITION (thin seam, noted)

- `finance_expenses.rs::personal_and_card_paid_lines_split` and
  `posted_claim_voids_through_correction_lifecycle` drive **real**
  `settlements::record_payment` (C05) against the expense payables via
  the `record_payment_to` helper (line ~691):
  `RecordSpec{kind inferred, targets:[open_item_id, amount]}` — the
  payment RECORDS, allocates, and settles the open item inside the same
  command tx. Void path: allocated claim void denied `FORBIDDEN`;
  unsettled void absorbs both items `CLOSED` + clearing `ABSORBED`.
- Recon side — `src/finance/reconciliation/service/rows.rs:685`
  `open_items()` iterates `["ar_open_items","ap_open_items"]` loading
  OPEN items as match right-side (direction-agnostic);
  `linkable_payments` (line 788) loads any RECORDED `payment_records`
  not already COMMITTED-linked; `matches.rs::produce_payments` maps
  `ap_item_ref` → `payments::record` + `apply_unapplied` inside one tx.
- `finance_reconciliation.rs::match_commit_books_payment_and_allocates_in_one_tx`
  proves the literal pattern on the AR side (invoice + credit line →
  RECEIPT payment claimed by `bank.statement_line` provider identity,
  journal `1000:120.0000:0.0000,1200:0.0000:120.0000`, replay
  byte-stable). No AP-side literal test exists — same thin-but-shared
  coverage G02 accepted on this engine (AP-3/4/5 precedent): the
  expense payable is an ordinary `ap_open_items` row and the engine is
  direction-agnostic, so the composition covers it. Not a gap, but
  named honestly: **no test matches a bank line to an expense payable**.

### A-5. Rejected claim produces zero ledger effect — PROVEN

- `finance_expenses.rs::rejected_claim_never_touches_the_ledger` —
  after REJECT: `count book_journals == 0`, `count
  ap_allocation_events == 0`, no payable rows; post denied
  `APPROVAL_REQUIRED`; replayed decide replays (idempotent); a fresh
  submit re-requests (nonce bump) reaching `SUBMITTED`.

## Journey B — Procure-to-pay: requisition → reservation → PO commitment → receipt → match → payable → payment → consumed/cancel/over-receipt

### B-1. Requisition → budget reservation (O02) — PROVEN

- `finance_procurement.rs::approved_po` helper (lines 585–617) is the
  normative ladder every PO test climbs: `create_req` → `submit_req` →
  `decide_req APPROVE` (reservation lands in the same tx) →
  `convert_req` (PO lines bound by `requisition_line_id`) →
  `submit_po` → `decide_po APPROVE`.
- `finance_procurement.rs::racing_requisitions_cannot_both_commit` —
  `RaceGate::new(2)`: two 600.0000 requisitions race a 1000.0000 HARD
  budget; `succeeded == 1`, `denied_count == 1` with
  `INSUFFICIENT_RESIDUAL`; `reserved == 600.0000`, `remaining == 400.0000`
  — no double-spend; exactly 1 `procurement.budget_shortfall` required
  WorkItem for the loser (counted at lines 784–790).
- `finance_procurement.rs::parked_requisition_retries_after_headroom_frees`
  — the parked reservation retries under its still-APPROVED approval
  once headroom frees; lands `APPROVED`, `reserved == 600.0000`.

### B-2. Approved PO = commitment, zero expense (O02) — PROVEN

- `finance_procurement.rs::golden_path_commitment_chain` — after
  approval: `reserved == 0`, `committed == 1000.0000`,
  `remaining == 9000.0000`; PO `APPROVED` with
  `committed_amount == 1000.0000`; **zero ledger effect**:
  `count book_journals == 0` and `count book_journal_lines == 0`.
- `finance_procurement.rs::po_approval_produces_zero_ledger_effect` —
  same invariant isolated: `committed == 1000.0000` while both journal
  tables stay empty. A commitment is tracked state, never a phantom
  expense.

### B-3. Goods receipt → stock-in at weighted-average (O02/O03) — PROVEN

- `finance_procurement.rs::partial_receipt_and_bill_states_tracked` —
  receipt 4 of 10: PO `PARTIALLY_RECEIVED`, `received_qty == 4.0`,
  `outstanding == 6.0`; budget `committed == 600.0000`,
  `accrued == 400.0000`, `forecast == 1000.0000` — disjoint stage
  buckets, never summed twice. Partial bill 2 of 4: `billing_state ==
  PARTIAL`, `billed_qty == 2.0`, `billed_value == 200.0000`; accrued
  200 / invoiced 200.
- `finance_inventory.rs::weighted_average_layer_math_exact` — receipt
  adds qty+value at `unit_cost 100.00000000`; issue removes at running
  average (`qty_delta -12`, `value_after` exact), 3
  `inv_valuation_layers` rows, DR/CR 1800.0000 journal legs balance.
- `finance_inventory.rs::failed_issue_rolls_back_stock_and_ledger` —
  a mid-command failure rolls back stock AND the journal (one tx).
- `finance_procure_to_pay.rs::receive_stock_folds_goods_and_binds_source`
  — the O02 receipt folds into O03 stock in the same tx with the GRNI
  journal (DR 1300 / CR 2999) and binds the source document;
  re-driving the command idempotently converges (no double fold).
- `finance_inventory.rs::concurrent_issues_cannot_violate_stock_policy`
  — barrier-released issues can't oversell stock.
- `finance_inventory.rs::backdated_movement_before_issue_rejects` —
  backdating before the latest priced outbound is denied; posted COGS
  never silently mutates.

### B-4. Bill match — 3-way with tolerance (O04) — PROVEN

- `finance_procure_to_pay.rs::three_way_binds_explicit_receipt_lines` —
  a bill binds PO line + specific receipt lines; consumption is
  recorded in `proc_match_consumptions` and drives O02's
  `billing::mark_billed` internally (matcher.rs:495–520 — single writer
  of billed counters).
- `finance_procure_to_pay.rs::inside_tolerance_audited_pass` — +1% ≤ 2%
  policy → `APPLIED` immediately **with the variance recorded**
  (`price_variance_pct == 1.000000` on the match line) — audited pass,
  never silent.
- `finance_procure_to_pay.rs::outside_price_tolerance_parks_then_approves`
  — +5% > 2% policy → `PENDING_TOLERANCE` + OPEN WorkItem; nothing
  consumed while parked (`billed == 0.0`); APPROVE applies →
  `billed == 10.0`, WorkItem `RESOLVED`.
- `finance_procure_to_pay.rs::outside_tolerance_reject_is_terminal` —
  REJECT → `REJECTED`, 0 consumptions, `billed == 0.0`, WorkItem
  RESOLVED, second decide denied `match_not_pending`.
- `finance_procure_to_pay.rs::racing_bills_never_double_consume` —
  barrier-driven racing bills; per-po-line availability is consumed
  transactionally so no quantity is billed twice.
- `finance_procure_to_pay.rs::apply_replay_converges_without_double_consume`
  — replayed apply converges onto the recorded match.

### B-5. Payable (C04) — PROVEN

- `finance_procure_to_pay.rs::inventory_ap_tie_out_agrees` — the FULL
  chain: PO → receipt → stock fold (GRNI +1000) → match →
  `payables::submit_bill` → `decide_bill` → `post_bill` → **GRNI nets
  to 0** and AP control `2100` carries the `1000.0000` credit;
  `match_tie_out` reports `agrees == true`. Control-account
  reconciliation is exact.
- `finance_procure_to_pay.rs::registered_bill` helper — bills arrive
  through real C02 `draft_document` → C04 `register_bill` commands, not
  fixtures.

### B-6. Payment (C05) — COVERED-BY-COMPOSITION (thin seam, noted)

- `finance_procurement.rs::mark_paid_bounded_by_billed` proves the
  PO-side tracking leg: `mark_paid` 400 of 600 billed → `invoiced ==
  200.0000`, `paid == 400.0000`; paying 300 more is denied
  `INSUFFICIENT_RESIDUAL` (bounded by billed−paid); same
  `settlement_ref` + same amount dedupes.
- `src/finance/procurement/billing.rs:225` — `mark_paid` is the
  registered `payment:record` hook (`service.rs:16`: "po.mark_paid →
  `payment:record`") that a settlements adapter invokes per settlement
  ref; it writes `proc_link_refs` SETTLEMENT rows and moves
  `proc_budgets` invoiced→paid. The money event itself is a C05
  `settlements::record_payment` against the payable — an
  `ap_open_items` row identical in type to the expense payables the O01
  tests settle end-to-end (A-4).
- Honest flag: **no single test runs `record_payment` on a
  matched-bill payable and then observes `mark_paid`**; the wire from
  settlements into `mark_paid` is an adapter contract (declared in the
  hook comment), not a call site inside settlements code. Both halves
  are proven on real rows of the same types — thin seam, not a gap.
  Follow-up tracked as observation O-1 in `decision.md`.

### B-7. PO consumed — PROVEN

- `finance_procurement.rs::cancellation_releases_only_outstanding` —
  after billing the remainder the PO reaches `lifecycle == "CLOSED"`,
  `billing_state == "FULL"`. `partial_receipt_and_bill_states_tracked`
  shows `billing_state` walking NONE→PARTIAL.

### B-8. Cancellation releases only outstanding — PROVEN

- `finance_procurement.rs::cancellation_releases_only_outstanding` —
  receive 4, bill 2, cancel the rest: `released_amount == 600.0000` (6
  outstanding × 100); `received_qty == 4.0` and `billed_qty == 2.0`
  **untouched**; `cancelled_qty == 6.0`, `outstanding == 0`;
  budget `committed == 0`, `accrued == 200.0000` (received−billed
  remainder still awaits billing), `invoiced == 200.0000`,
  `released == 1600.0000` (1000 reservation + 600 cancel),
  `remaining == 4600.0000`. Only the outstanding released — the
  received-not-billed tail stays open until billed, then `CLOSED`.

### B-9. Over-receipt beyond tolerance parks — PROVEN

- `finance_procurement.rs::over_receipt_parks_then_decision` — receipt
  11 vs ceiling 10 → `PENDING_TOLERANCE` + `work_item_id` present;
  **nothing applied while parked** (`received_qty == 0`,
  `breach_state == "FLAGGED"`); approver APPROVE → `POSTED`,
  `received_qty == 11.0`, `receivable_ceiling` raised to observed
  `11.0`, `breach_state == "APPROVED"`, PO `RECEIVED`,
  `accrued == 1100.0000`.
- `finance_procurement.rs::over_receipt_reject_discards` — REJECT
  applies nothing and terminalizes.
- `finance_procure_to_pay.rs::over_receipt_breach_frees_only_after_approval`
  — cross-lane: a match parked behind a `PENDING_TOLERANCE` receipt
  re-derives availability at decide time; the over-received quantity
  only becomes billable after the O02 receipt approval (m2 consumed
  across both receipts = 2 consumptions, `received == billed == 12.0`).

## Journey C — Projects/recurring: budget commitments vs actuals, occurrence-keyed drafts, hard-breach parks

### C-1. Project budget tracks commitments vs actuals (O05) — PROVEN

- `finance_projects.rs::pnl_separates_posted_committed_forecast` —
  one committed 600 hold + one ISSUED 500 invoice from the recurring
  lane: `pnl.posted.revenue == "500.0000"`,
  `pnl.committed.open_commitments == "600.0000"`,
  `pnl.forecast.recurring_expected > 0`, and **no blended `total` key**
  — the three buckets are separately labeled, never mixed.
- `finance_projects.rs::racing_commitments_cannot_overspend_hard_budget`
  — `RaceGate::new(2)` two 600 commits vs HARD 1000: exactly 1
  `SUCCEEDED`, headroom `400.0000`, 1 `BUDGET_DENIED` event. The denial
  is a recorded verdict (`CommitVerdict::Denied` carrying
  `work_item_id`) — `src/finance/projects/commitments.rs:270` mints a
  `projects.budget_shortfall` required WorkItem in the same tx.
- `finance_projects.rs::soft_budget_reports_overspend` — SOFT budget
  reports `-60.0000` overspend rather than denying.
- `finance_projects.rs::unpriced_time_carries_no_money` — unpriced time
  carries NULL money columns until `price_time` under the APPROVED rate
  version (write-once guard) — billable≠money until priced.

### C-2. Recurring schedule materializes occurrence-keyed drafts — PROVEN

- `finance_projects.rs::retried_occurrence_generates_no_duplicate_invoice`
  — `scan` materializes 1 occurrence for 2026-01-01; `generate`
  produces `state == GENERATED` with `draft_header_id` bound to a real
  `commercial_headers_v2` DRAFT row; a retried job replays the same
  generation (`converged == true`, same draft_header_id); SQL asserts
  exactly 1 commercial header and 1 occurrence — **no twin draft**.
- `finance_projects.rs::template_change_applies_prospectively` — v2
  effective 2026-02-01 at 200.0000 generates the Feb occurrence under
  `template_version_no == 2` while the January row stays frozen at
  `expected_amount == "100.0000"` — generated history is immutable.
- `finance_projects.rs::approval_intent_occurrence_creates_bound_approval`
  — APPROVAL_INTENT mode binds a REQUESTED P10 approval
  (`operation == "projects.recurring.issue"`) as the deliverable; no
  draft header (`draft_header_id` NULL).
- `finance_projects.rs::missed_occurrences_visible_and_repairable` —
  a FAILED occurrence is durable and repairable:
  `repair_occurrence` → `PENDING` → next `generate` → `GENERATED`.
- `finance_projects.rs::manual_renewal_parks_template_at_term` — MANUAL
  renewal parks the template `SUSPENDED` at term end + 1
  `projects.renewal_blocked` WorkItem — a parked work surface, not a
  silent lapse.
- `src/finance/projects/recurring.rs:930–951` — generation is a single
  command tx: resolve version-at-period → create draft or bound
  approval → `mark_occurrence_generated` — occurrence-keyed, replay
  convergent.
- **Note (not a gap):** per TASKS.md O05 reconciliation, `register_jobs`
  in the lane's registration.md is aspirational — occurrences are
  materialized by explicit `scan`/`generate` commands (what the tests
  drive); production `worker::Registry` wiring is downstream surface,
  not a missing invariant.

### C-3. Hard-budget breach parks, never silently fails — PROVEN

- `finance_projects.rs::racing_commitments_cannot_overspend_hard_budget`
  — the loser's commit stays `SUBMITTED` with `BUDGET_DENIED` recorded
  (event + shortfall WorkItem in one tx per commitments.rs:253–288);
  the winner's headroom `400.0000` is intact — parks visibly, never
  silently.
- `finance_projects.rs::wip_evaluation_and_gated_recognition` — WIP:
  `evaluate` produces a labeled `EVALUATION` row (`wip_amount ==
  "400.0000"`); a bare `recognize_wip` with a random approval id
  **fails** (unbound); bound path request→decide→recognize produces a
  `RECOGNITION` row referencing the evaluation; and
  `count commercial_headers_v2 == 0` — billable ≠ revenue: the WIP
  path mints no commercial document.

## Journey verdict matrix

| Journey | Links | PROVEN | COVERED-BY-COMPOSITION | GAP |
|---------|-------|--------|------------------------|-----|
| A — Expense | 5 | 4 | 1 (A-4 recon literal) | 0 |
| B — Procure-to-pay | 9 | 8 | 1 (B-6 payment wire) | 0 |
| C — Projects/recurring | 3 | 3 | 0 | 0 |
| **Total** | **17** | **15** | **2** | **0** |

Both thin seams are the same class G02 already accepted: a
direction-agnostic engine / identical-row-type primitive proven on its
own lane, composed at the seam rather than re-tested end-to-end. They
are recorded as observations, not findings — see `decision.md` O-1/O-2.
