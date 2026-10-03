# O06 — Operational finance acceptance gate: decision

**Verdict: ACCEPT**

Reviewed tip: `f889721dabec412dd10ad410fa5f28e31ff5b905`
(`finance-os/integration` at checkout). Contract
`finance-os-contracts/1.0.0` (locked). Reviewer lane:
`integration-review` — none of the reviewed code was implemented by this
lane.

## Basis

1. **Required suites re-run by the reviewer, sequentially, all green**
   (`evidence.md`): `cargo fmt --check`, `cargo test` (196/0/0),
   `cargo clippy --all-targets -- -D warnings`, `docker info`,
   `cargo test --manifest-path tests-container/Cargo.toml` (all
   container binaries executed on real `postgres:11-alpine`, none
   skipped — counts in evidence.md), `cargo clippy
   --manifest-path tests-container/Cargo.toml --all-targets -- -D
   warnings`. `SKIP_DOCKER_TESTS` unset; shared `target/` untouched; one
   cargo process at a time.
2. **All three normative journeys trace end-to-end on merged code**
   (`journey-trace.md`): 17 links — **15 PROVEN** by named tests on
   durable rows, **2 COVERED-BY-COMPOSITION** (thin seams, flagged), **0
   GAPs**:
   - Expense: claim → policy (ALLOW + recorded DENY trail) → exactly-one
     payable under replay and `RaceGate` race → real
     `settlements::record_payment` on the payable → rejected claim =
     zero journal/payable/allocation rows.
   - Procure-to-pay: requisition → hard-budget reservation (racing pair
     linearizes, loser parks with WorkItem) → approved PO = commitment
     with **zero** journal rows → receipt folds into weighted-average
     stock + GRNI in one tx → 3-way match with policy tolerance
     (inside-audited / outside-parked→decided) → payable posts with
     GRNI netting to 0 and AP control exact → payment leg → PO consumed,
     cancellation releasing only outstanding, over-receipt parking
     through a decision.
   - Projects/recurring: commitments-vs-actuals proven by the separated
     posted/committed/forecast P&L (no blended total) and the racing
     hard-budget pair (1 SUCCEEDED + BUDGET_DENIED + shortfall
     WorkItem); recurring materializes occurrence-keyed drafts that
     converge on retry, applies template versions prospectively, binds
     P10 approvals in APPROVAL_INTENT mode, repairs missed occurrences,
     parks MANUAL renewals visibly; WIP recognition is approval-gated
     and mints no commercial document.
3. **Independent review found no manufactured green**
   (`independent-review.md`): every sampled claim has real assertions on
   raw SQL; all races are barrier-driven (zero sleeps); no `#[ignore]`,
   no `|| true`, no deleted tests; all five wave migrations are
   byte-identical module↔registry; cross-module crash coherence holds by
   construction (one uow tx per command) and is kernel-proven
   (`killed_backend_mid_uow_*`, `killed_backend_mid_finalize_*` ran
   green); control-account reconciliation is exact
   (`inventory_ap_tie_out_agrees`: GRNI nets 0, AP 2100 credit =
   billed); TASKS.md reconciliation decisions verified against merged
   code — migration re-allocation (000135/136/137/140/141),
   `#[allow(dead_code)]` seam markers, `duplicate_mod` shim fix, the
   aspirational `register_jobs` note — all accurately logged, none
   contradict the code.
4. **Evidence-fidelity nits (recorded, not defects).** O01's evidence
   cites `postgres:17` (actual `postgres:11-alpine`); O02's evidence
   maps `golden_path_commitment_chain` over stages its siblings cover
   (coverage exists — the per-test mapping is loose); O05's evidence
   implies the `budget_shortfall` WorkItem is row-asserted (the test
   asserts the `BUDGET_DENIED` event that embeds `work_item_id`; the
   WorkItem is minted in code). Lane evidence overstates slightly in
   each case; the underlying coverage is real.

## Blocking findings

**None.** A REJECT would unblock nothing — E03/X02/enterprise packages
stay frozen; that bar is not met.

## Observations (non-blocking — recorded for the program, not fixed here)

- **O-1 — PO paid-mirror is an unwired adapter hook.**
  `procurement.po.mark_paid` (`payment:record`) moves `proc_budgets`
  invoiced→paid and writes SETTLEMENT link refs, but records no money
  event and has no call site in the merged settlements lane — its own
  doc comment (billing.rs:223) describes the intended wiring. PO-side
  `paid` counters can drift from `payment_records` until a downstream
  adapter wires it (natural owner: a later settlement-adapter/package
  task). Ledger truth (journals, open items, payment records) is
  unaffected. Journey leg B-6 stands on composition: the payable is an
  `ap_open_items` row and `record_payment` on those is proven
  end-to-end in O01/C05 lanes.
- **O-2 — AP-side bank-line match has no literal test.** The
  reconciliation engine loads `ap_open_items` + either-direction
  `payment_records` (`rows.rs:685/788`); its literal match-commit proof
  is AR-side only (`match_commit_books_payment_and_allocates_in_one_tx`).
  Same thin-but-shared coverage G02 accepted for AP-3/4/5. A cheap
  AP-direction regression test is a worthwhile follow-up.

Neither observation violates a §13 invariant, a ledger invariant, or a
§25 acceptance item; both are the same class of composition seam the
program has previously accepted.

## Unblocks

Per the DAG, ACCEPT releases the packages gated on O06 — including E03
(assets/prepaids/accruals/leases) and X02 — to `ready`.
