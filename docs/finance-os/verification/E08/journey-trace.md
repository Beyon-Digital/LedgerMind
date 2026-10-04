# E08 — Enterprise journey trace

Independent trace of the five enterprise journeys end-to-end through the merged
code, on `finance-os/integration` @ `eba66e9`. Every link names the test that
proves it; the named test was read in full and its assertions verified to be
real (raw-SQL reads on durable rows, not mocks; races barrier-driven). Verdicts:

- **PROVEN** — a named test asserts the link literally.
- **COVERED-BY-COMPOSITION** — no single test asserts the seam, but the seams
  on both sides are proven and the gap is a thin composition (flagged, not a
  blocker — same class the O06 gate accepted).
- **GAP** — no evidence. A GAP is a blocking finding.

All cited files live under `apps/core/tests-container/tests/` and execute
against real Postgres (testcontainers, `postgres:11-alpine`) — zero `#[ignore]`,
zero skipped.

---

## Journey 1 — Multi-book (E02)

| # | Link | Verdict | Evidence |
|---|------|---------|----------|
| 1.1 | One business source projects into primary + secondary books atomically | PROVEN | `finance_multibook.rs::batch_posts_all_books_atomically` — one `books.batch.post` commits 3 journals (primary + IFRS EUR + MGMT USD) in one UoW; 3 `book_effect_sources` rows carry map v1 + pinned rate provenance |
| 1.2 | Each book balances independently | PROVEN | same test — per-book `Σ debit == Σ credit` asserted on raw journal lines (primary 10/10, EUR leg at pinned 0.9000, REMAP accounts distinct) |
| 1.3 | Legacy queries still see PRIMARY only | PROVEN | `finance_multibook.rs::secondary_journals_never_pollute_legacy` — `chart_of_accounts`/`projected_ledger` move only by the primary ±500; `SECONDARY_BOOK_JOURNAL_ENTRY` events emitted but legacy event counts stay 1+1 |
| 1.4 | Batch failure rolls back every book | PROVEN | `finance_multibook.rs::batch_failure_rolls_back_everything` — PERIOD_CLOSED on one book → zero journals on all books, zero receipts |
| 1.5 | Secondary-only adjustments stay isolated | PROVEN | `finance_multibook.rs::secondary_only_adjustment_is_isolated` + `adjust_leg_uses_book_lines` — ADJUST book carries only its own lines; `chart_balance(EXPENSE)` unmoved |
| 1.6 | Book opening via declared procedure, never balance copy | PROVEN | `finance_multibook.rs::initialize_uses_declared_opening` — `DECLARED_OPENING` procedure + bound APPROVED approval + init row; primary shows 0 journals from initialize |
| 1.7 | Initialization gated on bound approval | PROVEN | `finance_multibook.rs::initialize_denied_without_bound_approval` — missing → FORBIDDEN; REQUESTED-but-undecided → APPROVAL_REQUIRED; book stays DRAFT |
| 1.8 | DRAFT books/maps deny writes | PROVEN | `finance_multibook.rs::draft_book_and_draft_map_are_denied` — `no_active_treatment_map`, `book_not_active` |
| 1.9 | Cross-entity book writes denied | PROVEN | `finance_multibook.rs::cross_entity_book_writes_are_denied` — map rule on foreign-entity book → `rule_book_scope`; foreign adjustment → FORBIDDEN |
| 1.10 | Adjustment gate refuses DRAFT/PRIMARY | PROVEN | `finance_multibook.rs::adjustment_gate_requires_active_secondary` — `book_not_active`, `adjustment_primary_book` |
| 1.11 | Conversion without bound rate denied | PROVEN | `finance_multibook.rs::conversion_without_rate_is_denied` — RATE_REQUIRED; 0 journals on both books (no 1:1 fallback) |
| 1.12 | Replay returns recorded rows | PROVEN | `finance_multibook.rs::replay_binds_the_same_rows` — same key → recorded receipt, no second journals |
| 1.13 | Map versioning supersedes | PROVEN | `finance_multibook.rs::map_activation_supersedes_prior_version` |

**Verdict: COMPLETE — 13/13 links PROVEN, 0 GAPs.**

## Journey 2 — FX (E01, §14.1 baseline)

| # | Link | Verdict | Evidence |
|---|------|---------|----------|
| 2.1 | 100 EUR @ 2.0000 settles @ 2.1000 → realized gain 10 | PROVEN | `finance_fx.rs::baseline_settlement_recognizes_ten` — legs exactly `(BANK, 210, 0)`, `(AR_CONTROL, 0, 200)`, `(FX_GAIN, 0, 10)` |
| 2.2 | Duplicate settlement recognizes nothing | PROVEN | `finance_fx.rs::duplicate_settlement_recognizes_nothing` |
| 2.3 | Partial settlement carries proportionally | PROVEN | `finance_fx.rs::partial_settlement_proportional_carry` — settlements at 4.0000 then 6.0000, carry 120 → 0 |
| 2.4 | Missing rate blocks, never silently 1:1 | PROVEN | `finance_fx.rs::missing_rate_blocks_then_manual_unblocks` — RATE_REQUIRED twice (incl. pinned-missing version); manual rate then unblocks |
| 2.5 | Same-currency conversion forbidden (not 1:1) | PROVEN | `finance_fx.rs::replay_binds_stored_version_not_today` — USD→USD → FORBIDDEN |
| 2.6 | Replay binds stored version, never today's | PROVEN | `finance_fx.rs::replay_binds_stored_version_not_today` — pinned v1 → realized 0.0000, legs 200/200 only |
| 2.7 | Feed updates never rewrite posted rows | PROVEN | `finance_fx.rs::feed_update_never_rewrites_posted` — v3 landing leaves SETTLE legs bound to v2's rate row (gain 10.0000, carry 0) |
| 2.8 | Revaluation versioned and reversed | PROVEN | `finance_fx.rs::revaluation_versioned_and_reversed` — +12 DR AR / CR unrealized; converge under same run_id; mirror reversal → carry back to 120 |
| 2.9 | Allocation reversal restores carry | PROVEN | `finance_fx.rs::allocation_reverse_restores_carry` — carry 200 restored; reversal legs AR 80 + FX_GAIN 4 vs CUSTOMER_ADVANCE 84 |

**Verdict: COMPLETE — 9/9 links PROVEN, 0 GAPs.** §14.1 baseline literally
asserted (100 @ 2.0000 → 2.1000 → +10 realized); versioned revaluation +
reversal; missing rate = RATE_REQUIRED, never 1:1, never today's rate on replay.

## Journey 3 — Intercompany saga (E05)

| # | Link | Verdict | Evidence |
|---|------|---------|----------|
| 3.1 | Two-sided saga PREPARED → RECONCILED across two real tenant planes | PROVEN | `finance_intercompany.rs::full_saga_reaches_reconciled_across_two_databases` — A commits, ship/receive, B accepts under bound approval → RECONCILED both sides |
| 3.2 | Half-committed stays visibly partial | PROVEN | `finance_intercompany.rs::side_commit_alone_leaves_visibly_partial_operation` — `SideACommitted`, `partial=true`, `IC_COUNTERPART_PENDING` work item OPEN on A; reconcile of partial group → FORBIDDEN |
| 3.3 | Replay/redelivery never duplicates | PROVEN | `finance_intercompany.rs::replay_and_redelivery_never_duplicate_due_to_due_from` — `Execution::Replay`, transport `duplicate:true`, claimed=0, replayed accept → APPROVAL_STALE |
| 3.4 | Sender never impersonates/commits receiver side | PROVEN | `finance_intercompany.rs::sender_context_never_commits_counterpart_side` — sender's resolve_rest on B fails; A-ctx on B → FORBIDDEN; auditor → FORBIDDEN; 0 journals |
| 3.5 | Cross-organization counterpart forbidden | PROVEN | `finance_intercompany.rs::cross_organization_counterpart_is_forbidden` |
| 3.6 | Counterpart rejection drives compensation, never deletion | PROVEN | `finance_intercompany.rs::counterpart_rejection_drives_compensation_required` — reject → COMPENSATION_REQUIRED + work item; second-actor mirror journal (both stand, legs inverted 0/100 vs 100/0); B stays REJECTED terminal |
| 3.7 | Crash between sides compensated as new effect with SoD | PROVEN | `finance_intercompany.rs::crash_between_sides_is_compensated_as_new_effect` — preparer can't self-mark or self-compensate (FORBIDDEN); second actor compensates; original journal intact; late delivery → B COMPENSATED with 0 journals |
| 3.8 | Accept requires bound APPROVED counterpart approval | PROVEN | `finance_intercompany.rs::accept_requires_bound_approved_counterpart_approval` — pending → APPROVAL_REQUIRED; wrong intent digest → FORBIDDEN; approved + right digest → SIDE_B_COMMITTED |
| 3.9 | Foreign-functional counterpart books through bound rate | PROVEN | `finance_intercompany.rs::foreign_functional_counterpart_books_through_bound_rate` — no USD→EUR rate → RATE_REQUIRED (not 1:1); denied accept doesn't consume approval; 100 USD @ 0.9 → 90 EUR legs; `rate_version_id` provenance stored on the row |

**Verdict: COMPLETE — 9/9 links PROVEN, 0 GAPs.** One side committing never
marks the group complete (§14.5); sender can't act as receiver; SoD on
compensation; failure recovery proven (rejection path + crash path).

## Journey 4 — Consolidation (E06)

| # | Link | Verdict | Evidence |
|---|------|---------|----------|
| 4.1 | Group config + source manifests + run | PROVEN | `finance_consolidation.rs::complete_run_eliminates_matched_pair_and_preserves_drilldown` — manifest pins head_seq/book_version/entity_config_version/membership_id/mapping_digest/cutoff per source |
| 4.2 | Missing subsidiary → INCOMPLETE, never silent | PROVEN | `finance_consolidation.rs::missing_subsidiary_makes_run_incomplete_not_silent` — end membership on C → manifest marks C `MISSING`, `source_missing` blocker, B's journals still written (honest partiality) |
| 4.3 | Elimination to separate cons book, sources untouched | PROVEN | `complete_run_…` — ELIMINATED via reviewed rule; 5 journals; `cons_*` rows zero on source planes; subsidiary heads/journals byte-identical post-run |
| 4.4 | Drilldown preserved | PROVEN | `complete_run_…` — drilldown cites `source_journal_id` per translated line |
| 4.5 | Group permission cannot widen source access | PROVEN | `finance_consolidation.rs::member_add_requires_source_membership` — group owner without tenant-C membership → member_add → FORBIDDEN (catalog proof step) |
| 4.6 | Unmatched intercompany blocks completeness | PROVEN | `finance_consolidation.rs::unmatched_intercompany_blocks_completeness` — half-open pair → INCOMPLETE `ic_half_open`, elimination UNRESOLVED, no cons journal |
| 4.7 | Unreviewed rule blocks; self-review denied (SoD) | PROVEN | `finance_consolidation.rs::unreviewed_rule_blocks_and_self_review_denied` — DRAFT rule → `elimination_rule_missing`; creator-as-reviewer refused |
| 4.8 | EUR subsidiary translates at pinned bound rate | PROVEN | `finance_consolidation.rs::eur_subsidiary_translates_at_pinned_rate` — group pinned `rate_version_id` (EUR:USD 2.0000); drilldown line source 10 EUR → 20 USD, provenance fields intact |
| 4.9 | Minority ownership explicitly unsupported | PROVEN | `finance_consolidation.rs::minority_ownership_is_unsupported` — 60% member_add → FEATURE_UNAVAILABLE |
| 4.10 | Run replay idempotent | PROVEN | `finance_consolidation.rs::run_replay_is_idempotent` — same key → single run row |

**Verdict: COMPLETE — 10/10 links PROVEN, 0 GAPs.** Run cannot call itself
complete with missing subsidiaries (§14.6); authorization tested across
pooled (A, C) and silo (B) tenants via `pool_tenant`/`silo_tenant` fixtures.

## Journey 5 — Close / reopen (E07)

| # | Link | Verdict | Evidence |
|---|------|---------|----------|
| 5.1 | Close definition lifecycle versioned | PROVEN | `finance_close.rs::close_definition_lifecycle_is_versioned` — DRAFT can't open runs (`definition_not_active`); CAS lifecycle (activate/revise/retire); stale CAS → VERSION_CONFLICT; run pins `definition_version`; one OPEN run per (book, period) |
| 5.2 | Definition specs validate totally | PROVEN | `finance_close.rs::definition_specs_validate_totally` — empty/dup/bad keys rejected before any write (0 rows) |
| 5.3 | Readiness deterministic + source-versioned, never a percentage | PROVEN | `finance_close.rs::readiness_is_source_versioned_and_stale_flagged` — book-head source token; post → stored verdict STALE; `readiness_pct` field absent |
| 5.4 | Cached readiness cannot bypass live blocker | PROVEN | `finance_close.rs::cached_readiness_cannot_bypass_live_blocker` — denied commit persists for_commit snapshot |
| 5.5 | Posting/close race serializes | PROVEN | `finance_close.rs::posting_racing_close_serializes` — both directions; holder `FOR UPDATE` + `wait_for_lock_waiter` (bounded `pg_stat_activity` poll — barrier, not sleep) |
| 5.6 | Hard blocker denies before soft waiver | PROVEN | `finance_close.rs::hard_blocker_holds_with_soft_checks_green` — `hard_blocker:required_items`; after resolve, soft waived via policy+note; two-stage SOFT_CLOSED → CLOSED; CLOSED rejects postings PERIOD_CLOSED |
| 5.7 | Soft blocker holds without policy/note | PROVEN | `finance_close.rs::soft_blocker_holds_without_policy_or_note` — non-waivable soft + note → `soft_blocker:soft_items`; period stays OPEN |
| 5.8 | Evidence + signoff gate commit | PROVEN | `finance_close.rs::evidence_and_signoff_gate_commit` — `evidence_missing:` → `signoffs_missing` → attested snapshot → commit passes, `signoffs_carried=1`; phantom check_key → `check_key_unknown` |
| 5.9 | Signoffs stale when source moves | PROVEN | `finance_close.rs::signoffs_stale_when_source_moves` — post after attestation → `signoffs_stale`; re-attest live eval → passes |
| 5.10 | Reopen invalidates dependents, not history | PROVEN | `finance_close.rs::reopen_invalidates_dependent_snapshots_and_accepts_postings` — bound approval required (unbound → FORBIDDEN); invalidations on READINESS_SNAPSHOT/REPORT_SNAPSHOT/PERIOD_MARK; run REOPENED; ≥3 snapshots persist; accepts posting; consumed approval → FORBIDDEN |
| 5.11 | LOCKED period never reopens | PROVEN | `finance_close.rs::locked_period_never_reopens` — valid bound approval exists, reopen still PERIOD_CLOSED |
| 5.12 | Denied commit persists gate snapshot | PROVEN | `finance_close.rs::denied_commit_persists_its_gate_snapshot` — snapshot + FAIL result durable in same UoW as DENIED receipt |
| 5.13 | DDL idempotent + append-only guards fire | PROVEN | `finance_close.rs::ddl_is_idempotent_and_append_only_guards_fire` — TENANT_DDL reapplies; UPDATE/DELETE on `close_readiness_results` raises append-only trigger error |

**Verdict: COMPLETE — 13/13 links PROVEN, 0 GAPs.** §14.7 held: reopen
invalidates dependent snapshots, historical evidence persists.

---

## Cross-cutting journeys covered by the traced tests

- **Schedules (E03)**: `schedule_retry_cannot_repost_period` (replay + FORBIDDEN
  repost), `changed_assumptions_preserve_posted_history` (v1 POSTED journal
  byte-intact; unapproved revise FORBIDDEN), `disposal_links_reversal_correctly`
  (`fa_journal_links.reverses_journal_id` per book), `impairment_posts_approved_adjustment`
  (unapproved FORBIDDEN; exact 200/200 legs), `capability_and_scope_denied`
  (DATA_ENTRY no `journal:post`; foreign tenant fails closed),
  `whole_schedule_replay_idempotent`, `accrual_settlement_and_prepaid_completion`.
- **Revenue (E04)**: `annual_invoice_defers_revenue` (billed 12000/recognized 0),
  `billing_and_recognition_are_independent` (negative deferred = contract asset),
  `recognition_occurrence_idempotent` + `racing_recognition_converges`
  (replay/different-key/race converge to one journal), `position_reconciles_at_every_step`,
  `modification_writes_new_version` + `modification_cumulative_catchup`,
  `credit_bounded_by_deferred_position` (INSUFFICIENT_RESIDUAL bound),
  `posting_before_schedule_refused`, `inactive_account_refused`,
  `scan_enqueues_due_jobs_idempotently`, `contract_events_append_only`.

**Aggregate: 74 enterprise tests across 7 files (fx 8, multibook 13, schedules 8,
revenue 14, intercompany 10 incl. the `#[path]`-shimmed module unit test,
consolidation 8, close 13) — every required journey link PROVEN by a named
test, 0 GAPs, 0 COVERED-BY-COMPOSITION.**
