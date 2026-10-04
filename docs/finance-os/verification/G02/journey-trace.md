# G02 — SME journey trace

Gate reviewer: `integration-review` lane. This trace walks the two §11
acceptance journeys end-to-end through the *merged* code on
`finance-os/integration` (`e2b3d6342a09655dada6a8ed7957dedb3e3a9d42`),
citing the exact `file:test` that proves each link. Every test cited here
was **read, not just name-matched** — the key assertions are quoted per
link. Tests live under `apps/core/tests-container/tests/` (Docker-backed,
real `postgres:11-alpine`) unless a `tests/` (pure) path is named.

## AR journey — invoice → receipt → bank import → match → recon commit → reporting → tools → preview

§11.5 requires: invoice 100.0000 + TEST_PROFILE tax 20.0000 (gross
120.0000); receipts 40 then 80; re-import of the same provider event must
not duplicate; reversed receipt reopens AR exactly; mirror on the AP
side; concurrent partial allocations.

### AR-1. Invoice issued with atomic posting + frozen snapshot (C02/C03)

- `finance_documents.rs::draft_issue_posts_atomically` — issue returns
  `INV-2026-1`; asserts DR 1200 = `3060.0000` with exactly 4 credit legs
  (grouped revenue + 3 tax components), 3 `tax_postings` rows, header
  `ISSUED` + `snapshot_digest` present, and the snapshot digest equals a
  re-computed sha256 over the canonical `payload` — the freeze is
  *verified*, not assumed. Payment-terms schedule row
  `2026-07-15|3060.0000|2.500000` asserted.
- `finance_documents.rs::failed_issue_leaves_nothing_posted` — an error
  after number allocation rolls back the counter too (no gap).
- `finance_documents.rs::concurrent_numbering_has_no_duplicates_or_gaps`
  — concurrent issue produces unique contiguous numbers.
- `finance_documents.rs::frozen_snapshot_rejects_in_place_edits` — edits
  to an issued document are refused; the snapshot is the frozen fact set.
- `finance_receivables.rs::materialize_at_issue_frozen_and_idempotent` —
  the wired issue hook materializes the AR open item in the *same*
  transaction; standalone `materialize_open_item` converges idempotently
  (`created:false`, same row, no second event). Asserts frozen facts:
  `3060.0000|3060.0000|2026-07-15|2.500000|2026-06-25|1200|USD|INV-2026-1|OPEN|NONE`.
  Draft (pre-issue) and issued Quote both denied `FORBIDDEN` — the item
  only exists for a posted posting-kind document.
- `finance_receivables.rs::zero_gross_invoice_materializes_as_noop` —
  zero-gross edge is a typed no-op, not a crash or a phantom item.

### AR-2. Receipt recorded + allocation locked (C05)

The §11.5 minimum journey is implemented literally:

- `finance_settlements.rs::ar_journey_receipts_dedupe_and_reopen` —
  issues the §11.5 invoice (100.0000 + TEST_PROFILE 20.0000 → 120.0000);
  records receipts 40 then 80; asserts journal lines
  `1000:40.0000:0.0000,1200:0.0000:40.0000` then the final
  `1000:80.0000:0.0000,1200:0.0000:80.0000`, open item `0|SETTLED`,
  account movements `AR 0 / revenue -100 / tax -20 / bank +120`; re-drives
  the same `(provider, provider_event_id)` under a **new** command key →
  `deduplicated=true`, same `payment_id`, `payment_records=2`,
  `book_journals=3`; `reverse` of the 80-allocation posts
  `1200:80.0000:0.0000,2200:0.0000:80.0000`, item back to `80|OPEN`,
  unapplied 80, a REVERSAL event appended while the APPLY count stays 2
  — reopen is *exact*, not approximate.
- `finance_settlements.rs::overpayment_lands_as_unapplied_cash` —
  overpaying 150 against a 120 item lands the residual 30 as unapplied
  cash (`2200` leg), never inflates the item.
- `finance_receivables.rs::partial_receipts_settle_open_item` — the C03
  path: partial allocations settle correctly across calls.
- `finance_receivables.rs::concurrent_allocations_linearize_without_drift`
  — `RaceGate`-barrier race of concurrent allocations: committed sums
  equal the item residual exactly, no drift.
- `finance_settlements.rs::concurrent_allocations_linearize_without_drift`
  (settlements-side race — two writers) likewise barrier-driven.

### AR-3. Bank statement import + dedupe (K01)

- `finance_bank_import.rs::staged_parse_commit_are_separate_phases` —
  STAGED → PARSED (3 rows, **0** bank lines) → COMMITTED (3 lines);
  provenance asserted: `parser_name:parser_version = csv:1`,
  `source_sha256` 64-hex, a registered `evidence_objects` row.
- `finance_bank_import.rs::reimport_same_source_does_not_duplicate` —
  second stage of the same source is `deduplicated=true`, same import_id;
  re-parse + re-commit land `committed:0, deduplicated:3`; total rows stay
  1 import / 3 lines.
- `finance_bank_import.rs::concurrent_imports_of_same_source_linearize` —
  `RaceGate(4)` concurrent stage calls all resolve to the same import_id;
  exactly 1 import, 1 job, 3 lines.
- `finance_bank_import.rs::import_commit_never_posts` — commit lands
  statement lines with `recon_status='QUEUED'` and **0**
  `book_journals` — the import pipeline cannot post money.
- `finance_bank_import.rs::ambiguous_equal_value_rows_preserved` — two
  equal-value rows stay distinct and produce exactly one
  `bank.line.ambiguous` WorkItem carrying both line ids.
- `finance_bank_import.rs::commit_replay_and_claim_dedupe` —
  commit-command replay returns the recorded outcome; claim dedupes.
- `finance_bank_import.rs::malformed_rows_surface_and_import_continues`,
  `all_malformed_import_completes_with_zero_lines`,
  `csv_and_ofx_parse_equivalent_statement`,
  `qfx_and_ofx_xml_variants_parse`,
  `closed_account_rejects_imports`,
  `stage_payload_is_bounded_and_content_hashed` — parser coverage +
  malformed-row typing + closed-account refusal + bounded payloads.

### AR-4. Match candidate selection (K02)

- `tests/finance_match_math.rs` — 27 pure proofs run in the default
  suite: exact one-to-one, within-tolerance difference recorded
  explicitly, outside-tolerance typed no-match, partial allocation of min
  residual on both sides, 1→N and N→1 grouping, many-to-many returns a
  typed `UNSUPPORTED` (never silent), `nn_requested_with_supported_rules`
  marks not-silent, unknown candidate id rejected (no fallback),
  `version_conflict_on_validate`, `shrunk_residual_is_insufficient`,
  `policy_version_must_match_candidate_binding`, sign/currency mismatch
  never pairs, duplicate subject refs rejected, date-window bounds,
  `bounded_search_caps_candidates_regardless_of_ledger_size`, candidate
  ids deterministic/order-independent and policy-version-bound,
  `rank_prefers_exact_then_token_overlap`, and proptests
  `prop_sum_conservation` / `prop_candidate_id_determinism` /
  `prop_bounded_candidate_space` / `prop_validate_roundtrip`.
- The engine is exercised on real rows inside K03: every
  `finance_reconciliation.rs` test drives `engine::generate` on imported
  `bank_statement_lines` — no mock engine.

### AR-5. Reconciliation commit, non-duplicating adjustments (K03)

- `finance_reconciliation.rs::match_commit_books_payment_and_allocates_in_one_tx`
  — generate → PROPOSED → confirm → commit books the receipt *and*
  allocates it to the open item in one transaction: journal
  `1000:120.0000:0.0000,1200:0.0000:120.0000`, line `MATCHED`, session
  line `COMMITTED|{match_id}`, produced payment claimed under provider
  identity `bank.statement_line` + `source_row_key` (the dedupe link to
  C05's own claim domain). Same-key replay is byte-identical.
- `finance_reconciliation.rs::reimport_same_statement_line_never_double_books`
  — the strongest non-dup proof: after commit, re-driving a C05
  `record_receipt` for the same `(bank.statement_line, row_key)` under a
  fresh key **deduplicates to the same payment** (1 payment total);
  `reverse_match` reopens the item to 120 and marks the line QUEUED;
  re-commit of the *reversed* match is denied (`match_not_confirmed`);
  a NEW confirmed proposal over the same line + item commits and still
  dedupes the payment identity — money moved once, ever.
- `finance_reconciliation.rs::adjustment_posts_journal_with_evidence_and_dedupes`
  — FEE adjustment posts a real journal
  `5000:40.0000:0.0000,1000:0.0000:40.0000` with classification + reason
  stored, line → `MATCHED`, session → `ADJUSTED|{adjustment_id}`;
  identical re-record dedupes to the same journal; different material
  under the same line → `IDEMPOTENCY_CONFLICT`; reason-less adjustment →
  `FORBIDDEN`.
- `finance_reconciliation.rs::line_ignore_and_park_dispositions` — the
  non-posting dispositions (IGNORED / PARKED) cover every line state.
- `finance_reconciliation.rs::close_out_ties_balances_and_resolves_all_lines`
  — close refuses while `unresolved_lines:4`; after one of each
  disposition it reports `committed:1, adjusted:1, ignored:1, parked:1`
  and `computed == asserted` closing; a late-committing line in the
  closed window marks the session `STALE` with a `STALE_MARKED` event.
- `finance_reconciliation.rs::close_refuses_when_balance_tie_fails` —
  closing balance that does not equal `opening + Σ lines` is refused
  (`balance_tie_failed`) even with all lines resolved; session stays
  `OPEN`.
- `finance_reconciliation.rs::idempotent_replay_is_byte_stable` —
  open/generate/commit replay byte-stably under the same keys.

### AR-6. Reporting + money snapshot (C08)

- `finance_sme_reports.rs::sme_aging_respects_cutoff_and_partial_allocations`
  — bucketed residuals at a cutoff honor partial allocations exactly.
- `finance_sme_reports.rs::sme_customer_statement_reconciles` —
  statement opening/closing and per-line rows reconcile.
- `finance_sme_reports.rs::sme_control_tie_out_clean_book` — planted
  §11.5-shaped activity (invoice 100 + receipt 40 + credit 25 +
  unapplied 10) yields AR row `gl_balance=35.0000`,
  `subledger_residual=35.0000`, `difference=0`, `clean=true`.
- `finance_sme_reports.rs::sme_control_tie_out_detects_planted_imbalance`
  — a planted imbalance is *detected* (`clean=false`), so the clean
  report is falsifiable, not a tautology.
- `finance_sme_reports.rs::sme_money_snapshot_projects_with_sources` —
  cash 55 / AR 60 / AP 60 / advance 15 projected from domain state; every
  figure carries a `source.basis` string; an unmapped
  `CUSTOMER_ADVANCE` account surfaces as a typed gap, not silent zero.
- `finance_sme_reports.rs::sme_report_snapshot_is_immune_to_concurrent_posting`
  — `RaceGate` concurrent posting does not move a pinned snapshot.
- `finance_sme_reports.rs::sme_reports_require_capability` —
  capability-gated.

### AR-7. `sme.*` read tools answer with cited facts (A02)

- `finance_agent_sme.rs::cash_movement_answers_cited_figures_and_deltas` —
  `sme.cash_movement` answers with figures that carry `citation`
  (`table:id` shaped) + `source.service`; deltas across a receipt are
  `ar_outstanding 0→120`; every fact grounded (`assert_grounded`).
- `finance_agent_sme.rs::aging_statements_and_status_reads_are_cited` —
  `sme.ar_aging` / `sme.ap_aging` buckets, `sme.customer_statement` math
  `120 − 25 = 95` closing asserted, `sme.document_status` /
  `sme.bill_status` / `sme.payment_status` report real lifecycle states.
- `finance_agent_sme.rs::read_tools_bound_pages_and_replay_cursors` —
  `limit=2` pages are disjoint and cursor replays are byte-stable.
- `finance_agent_sme.rs::unavailable_is_a_valid_answer` — random ids →
  `resource_absent` (typed), never invented data.
- `finance_agent_sme_evals.rs::sme_eval_matrix` — the deterministic eval
  matrix runs `cash_movement_answer_is_grounded`,
  `pay_the_bill_resolves_bill_version_payee`,
  `unsupported_or_absent_is_unavailable_never_invented`,
  `injection_cannot_grant_tools`, `preview_never_executes`.

### AR-8. `sme.preview_*` produces bound-approval artifacts, never executes (A02/P10)

- `finance_agent_sme.rs::preview_record_payment_resolves_bill_and_never_executes`
  — preview returns `VALID`, command `payments.payment.record`, residual
  diff `200→0`, non-empty `bound_digest`, `expected_version` bound; raw
  state shows `payment_records=0` and bill still `POSTED/200` —
  non-execution proven on rows, not on a flag. Same-key dedupe returns
  the same `preview_id`+`bound_digest`; stale version → `unavailable`.
- `finance_agent_sme.rs::preview_confirm_match_binds_version_without_executing`
  — the PROPOSED match stays PROPOSED; foreign-id → `resource_absent`;
  stale → `unavailable`.
- `finance_agent_sme.rs::preview_correct_document_binds_original_and_never_executes`
  — original stays `ISSUED`, 0 correction children; draft-original and
  stale-version denials typed.
- `finance_agent_sme_evals.rs` — `preview_never_executes` eval case.
- `finance_workflow.rs::preview_materialize_then_execute_inside_window` +
  `stale_preview_rejection_marks_and_denies` (P10 kernel) — the preview
  artifact only executes inside its bound window; stale previews are
  denied and marked.

## AP journey — bill → approval → payment → bank import → match → recon commit → reporting → tools

### AP-1. Bill drafted → approved (C04)

- `finance_payables.rs::bill_full_lifecycle_posts_and_materializes` —
  register → `RECEIVED`; post before approval denied `APPROVAL_REQUIRED`;
  submit creates an `approval.required` WorkItem carrying
  `workflow.approval.decide` + `bill:approve` and an approval row with a
  64-hex `bound_digest`; approve → `APPROVED`; post issues `BILL-2026-*`,
  materializes `ap_open_items` `3060.0000|3060.0000|0.0000|USD|2026-07-01|OPEN`
  (Net-30 computed), bill `POSTED`, event spine
  `REGISTERED>SUBMITTED>APPROVED>POSTED`, journal
  `2100:0.0000:3060.0000,5000:2600.0000:0.0000,2300:180,2300:180,2300:100`.
- `finance_payables.rs::sod_blocks_requester_self_approval` — SoD is
  enforced (`requester_neq_approver`).
- `finance_payables.rs::rejected_bill_never_posts_then_resubmit_posts` —
  rejection is terminal for posting; a fresh submit re-requests and
  posts normally.
- `finance_payables.rs::beneficiary_revision_move_invalidates_pending_post`
  — revising the beneficiary (bank `****4444`) between approve and post
  makes `post_bill` fail `APPROVAL_STALE/beneficiary_moved` — approvals
  bind facts, not just a bill id.
- `finance_payables.rs::concurrent_posts_one_commits` — `RaceGate`:
  exactly one concurrent post commits.

### AP-2. Payment recorded/released — C05 intents; K04 provider dispatch

- `finance_settlements.rs::ap_journey_payment_allocates` — the §11.5
  mirror: posted bill → payment → journal
  `2100:1000.0000:0.0000,1000:0.0000:1000.0000`, item `SETTLED`, AP
  control movement 0.
- `finance_settlements.rs::prepare_approve_release_sandbox_executes` —
  intent `PREPARED` → `APPROVED` (bound `external_effects` approval) →
  `release` → `RELEASED_SANDBOX` with a real journal and the item
  `SETTLED`, effect `CONFIRMED`, payment channel `SANDBOX` linked to the
  intent; a second release is denied `FORBIDDEN` and `payment_records`
  stays 1.
- `finance_settlements.rs::live_release_parks_disabled` —
  `RELEASED_LIVE` is a park, not a dispatch (live money movement stays
  disabled per §23).
- `finance_settlements.rs::expired_approval_denies_release` and
  `beneficiary_move_denies_release` — expiry and beneficiary moves both
  deny release; nothing executes on a stale bind.
- `finance_provider_payments.rs::sandbox_dispatch_settles_end_to_end` —
  K04: `submit_dispatch` → `ACCEPTED` (connector `submit_calls=1`,
  `psp-submit` effect `SUBMITTED`, `payment-release` effect
  `CANCELLED`); webhook `payment.submitted` → `SUBMITTED` (distinct
  from ACCEPTED); webhook `payment.settled` → `SETTLED` with payment
  channel `PROVIDER`, intent link, journal
  `2100:1000.0000:0.0000,1000:0.0000:1000.0000`, `source claim=1`,
  `payment_records=1`, 2 `PROCESSED` inbox rows.
- `finance_provider_payments.rs::webhook_replay_and_out_of_order_never_double_books`
  — exact replay under a new key → `deduplicated` (still 1 payment);
  re-publication under a different event id → `superseded`; out-of-order
  `accepted` after `settled` → `superseded`, dispatch stays `SETTLED`.
- `finance_provider_payments.rs::unverified_or_unregistered_webhook_parks_workitem`
  — signature-unverifiable/unregistered events park as WorkItems, never
  apply, never book.
- `finance_provider_payments.rs::outcome_unknown_parks_then_reconcile_resolves_once`
  — non-idempotent ambiguous submit parks `OUTCOME_UNKNOWN` + dead-letter
  + WorkItem; re-dispatch while parked denied and the connector is *not*
  re-called; provider status lookup resolves `confirmed` → `SETTLED` +
  payment booked exactly once via the same provider-source dedupe
  identity; a second reconcile is a typed denial.
- `finance_provider_payments.rs::attest_resolves_parked_dispatch` —
  operator attestation resolves the same parked state through the same
  provider-event path.
- `finance_provider_payments.rs::states_are_distinct_and_failed_is_terminal`
  — `payment.failed` is terminal (`FAILED` + dead-letter + WorkItem);
  a later `settled` records `CONFLICT`, never resurrects, never books.
- `finance_provider_payments.rs::live_dispatch_denied_absent_activation_approval`
  — a LIVE connection starts `PENDING_ACTIVATION`; dispatch is denied
  `FORBIDDEN/psp.activation_required` with `submit_calls()==0` and no
  dispatch row; `request_activation` → bound approval → `ACTIVE` ungates.
  The live path is present and *gated by approval*, not silently open.
- `finance_provider_payments.rs::settlement_feed_lands_deduped_bank_lines_for_recon`
  — `pull_settlement` stages provider report + normalized lines (2);
  `land_settlement` drives the **real K01 stage→parse→commit** pipeline:
  1 import, 2 rows, 2 `bank_statement_lines` (`QUEUED`, provider_ref
  set), settlement lines `LANDED` + linked; re-land and re-pull both
  `deduplicated`; a K03 `open_session` on the feed account attaches both
  landed lines — provider settlements flow into reconciliation.

### AP-3/AP-4/AP-5. Bank import → match → recon commit

Same K01/K02/K03 links as AR-3/AR-4/AR-5 (the pipeline is
direction-agnostic). AP-side exercises in context:

- `finance_reconciliation.rs::close_out_ties_balances_and_resolves_all_lines`
  mixes match/adjust/ignore/park dispositions.
- `finance_corrections.rs::vendor_refund_returns_money_and_reopens_bill`
  and `provider_chargeback_dedupes_under_redelivery` — AP money-return
  paths dedupe and reopen exactly.

### AP-6/AP-7. Reporting + tools

- `finance_sme_reports.rs::sme_vendor_statement_reconciles` —
  vendor statement ties.
- `finance_sme_reports.rs::sme_control_tie_out_clean_book` /
  `sme_control_tie_out_detects_planted_imbalance` — AP control row in
  the same tie-out.
- `finance_sme_reports.rs::sme_money_snapshot_projects_with_sources` —
  `ap_outstanding=60` projected and cited.
- `finance_agent_sme.rs::aging_statements_and_status_reads_are_cited` —
  `sme.ap_aging`, `sme.vendor_statement`, `sme.bill_status` cited.
- `finance_agent_sme_evals.rs` — `pay_the_bill_resolves_bill_version_payee`
  resolves bill + version + payee end-to-end.
- `finance_agent_sme.rs::preview_record_payment_resolves_bill_and_never_executes`
  — the AP-side preview (`payments.payment.record`).

## Coverage notes

- **`sme.preview_record_receipt`** shares `previews::preview_record`
  with `preview_record_payment` (a `payment=true/false` flag on the same
  proven path — dispatch arm `finance/copilot/sme/mod.rs:121-123`). The
  gate/mode/dedupe/bound-approval behavior is identical by construction.
  Recorded as thin-but-shared coverage, not a GAP.
- **Live (non-sandbox) provider dispatch** executes nowhere — by design
  this wave ships connector *contracts* with the live path gated on
  activation approval (`live_dispatch_denied_absent_activation_approval`
  proves the gate and the ungate path). `RELEASED_LIVE` parks
  (`live_release_parks_disabled`). No live money movement is claimed.
- **HTTP-level domain API**: there are no `/api/v2/finance/*` route
  adapters yet — the lane surface is the domain-command `uow` perimeter
  (driven directly in tests) plus the `sme.*` tools on the REST copilot
  perimeter (`/api/v1/copilot/tools{,/invoke}` through
  `copilot::tools::dispatch → sme_dispatch → sme::invoke`, commit
  `48c0e06`). §25's "deterministic end-to-end APIs" criterion is
  satisfied by the declarative contract table + `sme::invoke` +
  perimeter registration — all exercised. Route adapters remain a
  later-wave (Oxx) concern; recorded here as an observation, not a gap.
- All §11.5 required artifacts exist: partial (40), full (80), duplicate
  (provider-event + statement-line dedupe), and reversed (exact reopen)
  on both sides; concurrent partial allocations are barrier-proven.

**Verdict of the trace: no GAP markers — every journey link is proven by
a named, read-and-verified test.**
