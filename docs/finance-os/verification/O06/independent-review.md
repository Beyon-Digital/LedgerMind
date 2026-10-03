# O06 — Independent review of the operational wave (O01–O05)

Reviewer: `integration-review` lane — none of the reviewed code was
written by this lane. Method: read the lane's claimed proofs *as code*
(real assertions? barrier-driven, not sleep-driven? does the test fail if
the invariant breaks?), re-ran the full §22.3 suite on the integration
tip (`f889721dabec412dd10ad410fa5f28e31ff5b905`), audited `TASKS.md`
reconciliation decisions for the wave, and ran the §19.5
manufactured-green scan.

## 1. Per-lane proof audit

### O01 — expenses (`finance_expenses.rs`, 8 tests)

| Claimed proof | Audit result |
|---|---|
| `approved_claim_posts_exactly_one_payable` | **Real.** Asserts exactly one `ap_open_items` row at `150.0000`, replay dedupe onto the same row, and a `ref_conflict` WorkItem on conflicting replay. The post issues a real C02 BILL (BILL-2026-* series) — not a stub. |
| `rejected_claim_never_touches_the_ledger` | **Real.** SQL counts on `book_journals`, `ap_allocation_events`, payable rows — all 0; post denied `APPROVAL_REQUIRED`; replayed decide replays idempotently; fresh submit re-requests. |
| `concurrent_posts_commit_single_payable` | **Real, barrier-driven.** `RaceGate::new(3)` releases three `post_claim` calls simultaneously; asserts `ok == 1`, both losers carry only expected conflict codes, one non-CLOSED payable. Fails if the linearization breaks (two posts would count two payables). |
| `policy_deny_is_recorded_and_never_posts` | **Real.** DENY is a *committed evidence trail*: `DRAFT|DENY` stamps, 1 `policy_decisions` row, 1 `POLICY_DENIED` event, 0 bound approvals. Fails if a denial silently commits or binds an approval. |
| `personal_and_card_paid_lines_split` | **Real.** Two payables to different parties (100 employee / 200 card clearing); drives real `settlements::record_payment` (C05) — money events, not mocks. |
| `duplicate_receipt_flags_review_workitem` | **Real.** SUSPECT flag + required `expenses.receipt_duplicate` WorkItem + `DUPLICATE_FLAGGED` event; post blocked `FORBIDDEN:duplicate_review_pending` while flagged; override resolves the WorkItem. |
| `posted_claim_voids_through_correction_lifecycle` | **Real.** Allocated claim refuses void; unsettled void absorbs both items `CLOSED` + clearing `ABSORBED` via the C06 correction lifecycle. |
| `mileage_rates_version_by_effective_date` | **Real.** Effective-dated rate versions — no model constants. |

Evidence-fidelity note: O01's own evidence.md cites `postgres:17` —
the actual image is `postgres:11-alpine` (`testcontainers-modules
0.12.1` default, same as every lane). Documentation nit only; the code
claims are accurate.

### O02 — procurement (`finance_procurement.rs`, 26 tests)

| Claimed proof | Audit result |
|---|---|
| `golden_path_commitment_chain` | **Real, with an evidence-fidelity nit.** The test proves budget → reservation → conversion → commitment and asserts `reserved 0 / committed 1000 / remaining 9000` plus **zero journal rows** — but the lane's evidence describes it as covering receipt→accrue→billed→paid; those later stages live in sibling tests (`partial_receipt_and_bill_states_tracked`, `mark_billed_dedupes_and_conflicts`, `mark_paid_bounded_by_billed`). Coverage exists — the per-test mapping in O02's evidence overstates this single test's scope. |
| `po_approval_produces_zero_ledger_effect` | **Real.** `committed == 1000.0000` with `book_journals == 0` and `book_journal_lines == 0`. |
| `racing_requisitions_cannot_both_commit` | **Real, barrier-driven.** `RaceGate::new(2)`; `succeeded == 1`, loser `INSUFFICIENT_RESIDUAL`; `reserved == 600`, `remaining == 400`; exactly 1 `procurement.budget_shortfall` WorkItem counted. |
| `parked_requisition_retries_after_headroom_frees` | **Real.** Parked reservation re-executes under the still-APPROVED approval; `APPROVED`, `reserved == 600`. |
| `cancellation_releases_only_outstanding` | **Real.** Receive 4 / bill 2 / cancel rest → `released 600`, received+billed untouched, `cancelled 6`, `committed 0 / accrued 200 / invoiced 200 / released 1600 / remaining 4600`; finishes billing → `CLOSED`/`FULL`. Exact stage math, no double-counting. |
| `over_receipt_parks_then_decision` + `over_receipt_reject_discards` | **Real.** `PENDING_TOLERANCE` + WorkItem; nothing applied while parked (`received_qty == 0`, `FLAGGED`); APPROVE posts + raises ceiling to observed; REJECT discards terminal. |
| `partial_receipt_and_bill_states_tracked` | **Real.** Disjoint stage buckets verified at each step (committed 600 / accrued 400 / forecast 1000; partial bill → accrued 200 / invoiced 200). |
| `duplicate_receipt_dedupes_idempotent` / `receipt_ref_conflict_parks_workitem` / `mark_billed_dedupes_and_conflicts` | **Real.** Same-doc dedupe onto recorded row (`deduplicated` flag, applied once); same-ref-different-material → `IDEMPOTENCY_CONFLICT` + WorkItem — never a silent merge. |
| `mark_paid_bounded_by_billed` | **Real for what it is.** `paid` bounded by `billed−paid` residual, dedupe by settlement_ref. Caveat — `mark_paid` is a **tracking counter** (`proc_budgets` invoiced→paid + `proc_link_refs` SETTLEMENT), not a money event: it posts no journal and mints no `payment_records` row. The comment at `billing.rs:223` says "the settlements lane calls this when a payment covers the bill" — **no call site exists** in merged settlements code (verified by grep). The paid mirror is operator/adapter-driven; see observation O-1. |
| `soft_budget_commits_over_limit` / `unbudgeted_po_commits_nothing` | **Real.** SOFT allows overspend (`remaining == -200.0000` tracked, never denied); unbudgeted PO commits nothing. |

### O03 — inventory (`finance_inventory.rs`, 15 tests)

| Claimed proof | Audit result |
|---|---|
| `weighted_average_layer_math_exact` | **Real.** `unit_cost == 100.00000000`, running-average issue math (`qty_delta -12`, exact `value_after`), 3 `inv_valuation_layers` rows, balanced DR/CR `1800.0000` journal legs. |
| `failed_issue_rolls_back_stock_and_ledger` | **Real.** Mid-command failure rolls back BOTH stock rows and journal lines — the single-tx claim is exercised, not asserted by inspection. |
| `concurrent_issues_cannot_violate_stock_policy` | **Real, barrier-driven.** Racing issues can't oversell; losers denied, not partial. |
| `receipt_replay_does_not_double_add` | **Real.** Replayed receipt converges — no double qty/value. |
| `reservation_overallocate_fails_and_consume_drains` | **Real.** Over-allocation denied; consume drains reservation exactly. |
| `backdated_movement_before_issue_rejects` | **Real.** Backdating before the latest priced outbound denied — posted COGS can't silently mutate. |
| `transfer_preserves_qty_value_through_in_transit` / `transfer_cancel_returns_remainder` | **Real.** In-transit preserves qty+value; cancel returns remainder to origin. |
| `landed_cost_adjustment_moves_average` / `stock_take_qty_adjustment_derives_value` / `uom_conversion_folds_in_base_units` / `return_issue_restores_at_average` / `zero_value_and_zero_qty_rules` / `weighted_average_full_draw_clears_value` / `issue_on_empty_stock_denied` | All reviewed at signature+assertion level: real SQL/math asserts on durable rows; policy is WEIGHTED_AVERAGE-only by CHECK+service. |

### O04 — matching (`finance_procure_to_pay.rs`, 14 tests)

| Claimed proof | Audit result |
|---|---|
| `receive_stock_folds_goods_and_binds_source` | **Real.** O02 receipt folds into O03 stock + GRNI journal (DR 1300 / CR 2999) in one tx; re-drive idempotent. |
| `inventory_ap_tie_out_agrees` | **Real and load-bearing.** Full chain PO→receipt→fold→match→`submit_bill`→`decide_bill`→`post_bill`; GRNI nets to 0, AP control `2100` = `1000.0000` credit; `match_tie_out` `agrees == true`. Control-account reconciliation is exact, not approximate. |
| `two_way_*` / `three_way_binds_explicit_receipt_lines` | **Real.** Bills arrive via real C02 `draft_document` + C04 `register_bill`; three-way binds explicit receipt lines; consumption rows in `proc_match_consumptions`; PO billed counters move only through `billing::mark_billed` (single-writer invariant verified in matcher.rs:495–520 + rows.rs:8). |
| `inside_tolerance_audited_pass` | **Real.** In-tolerance variance is *recorded* (`price_variance_pct == 1.000000`) — audited pass, not silent. |
| `outside_price_tolerance_parks_then_approves` / `outside_tolerance_reject_is_terminal` | **Real.** Park → OPEN WorkItem → decide applies or terminalizes; `match_not_pending` on re-decide. |
| `over_receipt_breach_frees_only_after_approval` | **Real, cross-lane.** Match re-derives availability at decide time; over-received qty funds only after the O02 receipt decision (2 consumptions across both receipts). |
| `racing_bills_never_double_consume` | **Real, barrier-driven.** "no quantity is billed twice (barrier, no sleeps)" — verified: `RaceGate`, per-line availability consumed transactionally. |
| `apply_replay_converges_without_double_consume` / double-bill tests | **Real.** Replays converge onto the recorded match; duplicate physical bill → conflict path, never double consumption. |
| Matching never posts bills | **Verified in code.** `matcher.rs:159–161` accepts bills in `Received|Submitted|Approved`; posting is the separate C04 lifecycle (`submit_bill`/`decide_bill`/`post_bill`) — the boundary holds. |

### O05 — projects (`finance_projects.rs`, 13 tests)

| Claimed proof | Audit result |
|---|---|
| `racing_commitments_cannot_overspend_hard_budget` | **Real, barrier-driven.** `RaceGate::new(2)`; exactly 1 `SUCCEEDED`, headroom `400.0000`, 1 `BUDGET_DENIED` event. Evidence-fidelity nit: the lane claims the shortfall WorkItem is asserted — the test counts the `BUDGET_DENIED` *event* (whose payload embeds `work_item_id`); the `projects.budget_shortfall` WorkItem is genuinely minted (`commitments.rs:270`, `shortfall_work_item`) but the row count isn't asserted directly, unlike O02's equivalent test. Code truth > claim nuance — no defect. |
| `soft_budget_reports_overspend` | **Real.** `-60.0000` reported, not denied. |
| `unpriced_time_carries_no_money` | **Real.** NULL money columns until `price_time` under APPROVED rate version; write-once guard. |
| `retried_occurrence_generates_no_duplicate_invoice` | **Real.** Retry converges (`converged == true`, same draft_header_id); SQL asserts exactly 1 `commercial_headers_v2` + 1 occurrence — no twin draft. |
| `template_change_applies_prospectively` | **Real.** v2 at 200.0000 applies to Feb occurrence (`template_version_no == 2`); January stays frozen `100.0000` — generated history immutable. |
| `pnl_separates_posted_committed_forecast` | **Real.** Posted 500 / committed 600 / forecast > 0 as separately-labeled buckets; asserts *no* blended `total` key exists. |
| `approval_intent_occurrence_creates_bound_approval` | **Real.** REQUESTED approval `operation == "projects.recurring.issue"`; `draft_header_id` NULL — intent IS the deliverable. |
| `missed_occurrences_visible_and_repairable` | **Real.** FAILED row → `repair_occurrence` → `PENDING` → `generate` → `GENERATED`. |
| `manual_renewal_parks_template_at_term` | **Real.** `SUSPENDED` lifecycle + 1 `projects.renewal_blocked` WorkItem. |
| `wip_evaluation_and_gated_recognition` | **Real.** Evaluation labeled row; bare recognize with unbound approval FAILS; bound request→approve→recognize path works; `count commercial_headers_v2 == 0` — billable ≠ revenue enforced. |
| `allocation_run_distributes_pool_exactly` | Reviewed: distributes the pool with deterministic rounding, sums exact. |

## 2. §19.5 manufactured-green scan — CLEAN

| Pattern | Result |
|---|---|
| `#[ignore]` in wave test files | **None** — grep over all 5 lane test files and the whole `tests-container/` tree: 0 hits. |
| `|| true` / failure-masking shell | **None** — 0 hits in wave test files, lane sources, or proposal dirs. |
| Unbounded sleeps / timing races | **None.** Only occurrence of "sleep" is the comment "barrier, no sleeps" (`finance_procure_to_pay.rs:1556`). Every concurrency proof uses `RaceGate` (tokio Barrier) — verified in `concurrent_posts_commit_single_payable`, `racing_requisitions_cannot_both_commit`, `racing_commitments_cannot_overspend_hard_budget`, `concurrent_issues_cannot_violate_stock_policy`, `racing_bills_never_double_consume`. |
| Deleted test files / deleted assertions | **None.** `git log --diff-filter=D` on `finance-os/integration` over `apps/core/tests*` + `src/finance` returns empty. Wave commits are additive test files. |
| Module↔registry migration byte-diff | **All 5 wave migrations byte-identical** (`cmp -s`): expenses `tenant.sql` == `m20261003_000135`, procurement == `000136`, inventory == `000137`, matching == `000140`, projects == `000141`. The registered migration `include_str!`s the same file the module's `TENANT_DDL` exposes — one source of bytes. |
| UI-screenshot evidence | **None used.** Every claim is backed by container-suite tests asserting raw SQL on `postgres:11-alpine`. This gate itself runs no UI. |
| Skipped DB suites recorded as passed | **None.** `docker info` exit 0 verified before the container run; the suite EXECUTES (see `evidence.md` counts). The `if skip() { return }`/`fixture … else { eprintln!("skip: docker unavailable"); return }` early-outs exist in every lane test but never fired — Docker was present throughout. |

## 3. Cross-module partial-commit check — no defect found

§19.5's specific fear: a mid-journey crash leaving double-posted or lost
effects.

- **Single-transaction commands.** Every journey step is one
  `uow::execute` command: expense `post_claim` issues the BILL + writes
  the payable + journal atomically; `match apply` consumes availability
  + marks billed + emits events in one tx (matcher.rs:736);
  `generate_occurrence` resolves version + creates draft/approval +
  marks the occurrence (recurring.rs:930–951);
  `receive_stock` folds + posts GRNI in one tx. A crash inside any
  command rolls back the whole command — atomicity is structural.
- **Crash between commands leaves a coherent state.** E.g. crash after
  `record_receipt` but before match = accrued GRNI + unbilled accrual —
  a *defined* state; crash after `post_bill` before `mark_paid` =
  posted payable awaiting settlement — defined. No transition can
  strand a half-written object because commands don't span writes
  across transactions.
- **Kernel-level crash proofs apply.** The wave inherits
  `finance_commands.rs::killed_backend_mid_uow_leaves_nothing_and_recovery_is_truthful`
  (real `pg_terminate_backend` mid-UoW — no partial state, honest
  recovery) and
  `finance_jobs.rs::killed_backend_mid_finalize_reclaims_the_job`
  (crash between commit and publish loses no intent). These ran green
  on this tip (see evidence.md counts).
- **Replay/dedupe at every seam.** Command envelopes carry idempotency
  keys; `command_slot`-derived secondary ids (expense second payable,
  match consumptions) make retries converge: proven by
  `duplicate_receipt_dedupes_idempotent`,
  `mark_billed_dedupes_and_conflicts`,
  `apply_replay_converges_without_double_consume`,
  `retried_occurrence_generates_no_duplicate_invoice`,
  `approved_claim_posts_exactly_one_payable` (replay dedupe),
  `concurrent_posts_commit_single_payable` (replay-safe under race).
- **Control-account reconciliations exact.**
  `inventory_ap_tie_out_agrees` nets GRNI to 0 and leaves AP control
  2100 = billed amount credit, `agrees == true`. No drift, no
  approximation.

## 4. TASKS.md reconciliation decisions for this wave — verified

Read the progress log and table rows (TASKS.md lines 59–64, 142–148).
The controller's recorded reconciliation decisions for O01–O05:

- **O01** (log line 142): migration `000135` registered — `000134` was
  E01's, re-allocated on integration; `rate_version_id: None` at the two
  expense→payable issue sites because the E01 field landed mid-flight;
  `schema_diff` +7 `expense_*` tables. Decision is sane: the payable
  issue path doesn't need a rate version; documented honestly.
- **O02** (line 143): `000136` registered (requested `000134` stale);
  `#[allow(dead_code)]` on 4 O04-reserved seams — forward seams
  explicitly allowed rather than deleted or faked.
- **O03** (line 144): `000137` (third lane to request `000134`);
  `schema_diff` +13 `inv_*` tables; backdate-before-issue rule logged.
- **O04** (line 147): `000140` registered; `#[allow(dead_code)]` on 4
  seams; `finance_procure_to_pay` shim switched to re-export
  (`duplicate_mod` fix — the shim mirrors the module, verified
  byte-identical above).
- **O05** (line 148): `000141`; `schema_diff` +23 `proj_*`;
  `register_jobs` in registration.md recorded as *aspirational* — no
  production `worker::Registry` call site. Honest log entry; materialize
  path is command-driven (see journey C-2 note).
- Allocation ledger (all five lanes merged via integration PRs
  #88/#89/#90/#95/#93, integrated SHAs d370587/d5b0619/70b22e7/287cfe8/
  766b1ad) matches `progress.json` `merged_verified` rows.

No reconciliation decision contradicts the merged code I read. The
`#[allow(dead_code)]` seam annotations are transparent forward-compat
markers, not hidden dead paths.

## 5. Findings

No manufactured green, no partial-commit defect, no inexact control
accounts, no UI-evidence substitution found. **0 blocking findings.**

Two observations (non-blocking, recorded in `decision.md`):

- **O-1 (thin seam).** `procurement.po.mark_paid` — the
  `payment:record` adapter hook — has no call site in the merged
  settlements lane (billing.rs:223 comment describes the intended
  wiring). PO paid-stage counters can therefore drift from
  `payment_records` reality until the adapter is wired downstream.
  Money state itself (journals, `ap_open_items` lifecycle,
  `payment_records`) is exact — this is a derived-counter seam, not a
  ledger defect.
- **O-2 (thin seam).** No literal test matches a bank statement line to
  an AP-side open item (the K-lane literal proof is AR-side); the
  direction-agnostic engine covers it — same class G02 accepted.
