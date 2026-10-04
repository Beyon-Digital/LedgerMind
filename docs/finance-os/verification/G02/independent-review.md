# G02 — Independent review

Reviewer: `integration-review` lane. The reviewer wrote none of the code
under review. Method: read the actual test bodies behind each lane's
claimed proofs, check the TASKS.md progress-log reconciliation decisions
against the merged commits, and scan for manufactured-green patterns per
handoff §19.5.

## Lane-by-lane audit of claimed proofs

| Lane | Claim audited (proposal evidence) | Finding |
|------|-----------------------------------|---------|
| C01 parties/master data | beneficiary append-only, import never merges dupes | `finance_parties.rs::beneficiary_revision_chain_is_append_only`, `import_never_merges_duplicate_names`, `bank_detail_change_invalidates_pending_approval` — real row-level assertions: revision chains append, duplicate names stay distinct rows, a bank change between register and approve invalidates the pending approval. PASS |
| C02 document kernel | atomic issue, frozen snapshot, no number gaps | `finance_documents.rs::draft_issue_posts_atomically` asserts the exact journal decomposition (DR 1200 3060.0000, 4 grouped credit legs, 3 tax_postings) *and* re-computes the snapshot sha256 over the canonical payload — the freeze is verified against a recomputed digest, not trusted. `failed_issue_leaves_nothing_posted` proves the number counter rolls back. `frozen_snapshot_rejects_in_place_edits` proves in-place edits are refused. PASS |
| C03 receivables | issue materializes open item; partial allocations exact | `finance_receivables.rs::materialize_at_issue_frozen_and_idempotent` — materialization happens *inside* the issue tx (standalone converge returns `created:false`); frozen row `3060.0000|…|1200|USD|INV-2026-1|OPEN|NONE` asserted verbatim. `concurrent_allocations_linearize_without_drift` is `RaceGate`-driven. PASS |
| C04 payables | approval lifecycle, SoD, approval staleness | `finance_payables.rs::bill_full_lifecycle_posts_and_materializes` — `APPROVAL_REQUIRED` denial precedes approval; the approver WorkItem carries `workflow.approval.decide` + `bill:approve`; `bound_digest` is 64-hex; event spine `REGISTERED>SUBMITTED>APPROVED>POSTED`; journal asserted verbatim. `sod_blocks_requester_self_approval`, `beneficiary_revision_move_invalidates_pending_post` (`APPROVAL_STALE/beneficiary_moved`). PASS |
| C05 settlements | intents, allocation locking, journey | `finance_settlements.rs::ar_journey_receipts_dedupe_and_reopen` is §11.5 verbatim (100+TEST_PROFILE 20 → 120; receipts 40/80; provider-event re-drive dedupes to the same payment under a new key; reversal reopens exactly with REVERSAL appended). Intent fencing verified in code — `intents.rs` release claims `external_effects` via a fenced `UPDATE … WHERE state='APPROVED' … RETURNING fencing` (line ~628) — a second `release` is denied `FORBIDDEN` in `prepare_approve_release_sandbox_executes`. PASS |
| C06 corrections | credits/refunds/reversals exact | `finance_corrections.rs::credit_apply_preserves_residual_math`, `refund_clawback_frees_and_consumes`, `whole_receipt_reversal_reopens_exact`, `correction_replay_is_byte_stable`, `concurrent_corrections_linearize` (RaceGate), `provider_chargeback_dedupes_under_redelivery`, `credit_note_void_unwind_reopens_items`. Reversals append, never delete. PASS |
| C07 delivery | deterministic render, once-only delivery, recovery | `finance_delivery.rs::render_is_deterministic_and_content_addressed`, `deliver_once_sends_records_and_receipts`, `crash_mid_delivery_recovers_without_double_send` (real crash via `pg_terminate_backend` failpoint), `permanent_failure_dead_letters_to_workitem_then_requeue`, `delivery_failure_does_not_reverse_invoice`. PASS |
| C08 reporting | aging/statements/tie-out/money snapshot | `finance_sme_reports.rs` — `sme_control_tie_out_clean_book` (difference 0 on a planted §11.5 book) *and* `sme_control_tie_out_detects_planted_imbalance` (falsifiability — the clean verdict is not a tautology); `sme_money_snapshot_projects_with_sources` asserts every figure carries `source.basis` and unmapped accounts surface typed gaps; `sme_report_snapshot_is_immune_to_concurrent_posting` is barrier-driven. PASS |
| K01 bank import | staged phases, dedupe, never posts | `finance_bank_import.rs::staged_parse_commit_are_separate_phases` proves phase separation (0 bank lines after parse); `reimport_same_source_does_not_duplicate` proves content-claim dedupe; `concurrent_imports_of_same_source_linearize` is `RaceGate(4)`; `import_commit_never_posts` asserts **0** `book_journals` after commit. PASS |
| K02 match engine | bounded deterministic matching | `tests/finance_match_math.rs` — 27 pure proofs + 4 proptests (sum conservation, candidate-id determinism, bounded candidate space, validate roundtrip). N-to-M returns a *typed* unsupported verdict; unknown candidate ids are rejected, never fallen back. PASS |
| K03 recon commit | one-tx commit, non-dup, tie-out close | `finance_reconciliation.rs` — `match_commit_books_payment_and_allocates_in_one_tx` asserts the payment is claimed under the `bank.statement_line` provider identity (the C05 dedupe domain) inside the commit tx; `reimport_same_statement_line_never_double_books` drives a *C05* `record_receipt` for the same line key under a new command key and still dedupes to the same payment — money moves once across command surfaces; `close_refuses_when_balance_tie_fails` proves the balance tie is a real gate; `close_out_…` proves all four dispositions + STALE marking. PASS |
| K04 PSP connector | sandbox dispatch, webhook dedupe, live gate | `finance_provider_payments.rs` — `sandbox_dispatch_settles_end_to_end` (ACCEPTED→SUBMITTED→SETTLED distinct states, journal asserted, effect lifecycle `SUBMITTED`/`CANCELLED`/`CONFIRMED`); `webhook_replay_and_out_of_order_never_double_books` (replay→`deduplicated`, re-publication→`superseded`, retrograde→`superseded`); `outcome_unknown_parks_then_reconcile_resolves_once` (parked effect + dead-letter + WorkItem; parked re-dispatch denied without re-calling the connector; reconcile books exactly once); `states_are_distinct_and_failed_is_terminal` (late `settled` on a FAILED dispatch records CONFLICT); `live_dispatch_denied_absent_activation_approval` (`submit_calls()==0` until a bound activation approval lands); `settlement_feed_lands_deduped_bank_lines_for_recon` (real K01 pipeline: staged→parsed→committed QUEUED lines, re-land dedupes, lines attach to a recon session). PASS |
| A01 grounded copilot | injection wall, cited facts, approval adapter | `finance_agent_grounding.rs` — `injection_document_grants_no_tools` (a resolved document cannot smuggle a grant), `memory_note_cannot_override_journal_truth`, `mutating_tool_flows_through_bound_approval_to_receipt`, `unbounded_query_refused_before_connecting`. PASS |
| A02 SME tools | declared contracts, mode/capability gates, preview non-execution | `finance_agent_sme.rs::gates_unknown_tools_modes_capabilities_and_args` — unknown tool→`FEATURE_UNAVAILABLE`, act-mode read→`FORBIDDEN`, ask-mode preview→`FORBIDDEN`, smuggled `grant_capability`→`FORBIDDEN`, unknown/missing args→`FORBIDDEN`, `limit>MAX_PAGE`→`FORBIDDEN`; `preview_record_payment_resolves_bill_and_never_executes` proves non-execution **on raw rows** (`payment_records=0`, bill still POSTED/200); `finance_agent_sme_evals.rs::sme_eval_matrix` adds the deterministic eval gate. PASS |

## TASKS.md reconciliation decisions — verified in merged code

- **P07 posting-lock-order deadlock fix (`8dfdd46`)**: real — `posting/bridge.rs`
  still calls `context::lock_profile_key_share` at the fixed lock position
  on the first-posting stamp path; the commit message documents the
  head-vs-FK deadlock pattern it closed. `concurrent_posts_to_same_book_commit`
  and the `finance_harness_faults::lock_cycle_yields_one_deadlock_victim`
  class stay green.
- **C02 PR #75 review rounds**: landed commits exist and are substantive —
  `83174a2` (dimensional nets, inclusive tax base, snapshot store,
  book-scoped period locks, void schedule cancel), `50cec2e` (void
  coordination, zero-gross credit-note issue, apply-vs-apply lock order),
  `db35ee0` (per-target reversal identity — fixes a real PK collision on
  multi-allocation void; credit-link effect gate). These are bugfix-class
  changes, not comment churn — the review rounds found real defects.
- **C05 intent fencing**: `external_effects` claims are fenced
  (`fencing + 1`, `state='APPROVED'` precondition, lease owner) in
  `intents.rs`; release dedupe proven by test.
- **A02 contract-mode/capability gates**: the declarative `TOOLS` table
  (`contract.rs`) is the only dispatch truth — `contract()` returns `None`
  for undeclared ids so a prompt cannot add rows; the perimeter registry
  (`copilot/tools.rs`, commit `48c0e06`) generates rows from the same table
  with reads→`ledger:read`/ReadOnly and previews→`copilot:write`/Mutation.
- **Ledger count nit (non-blocking)**: TASKS.md says A02 merged "12
  declarative contracts (7 reads + 5 act previews)". The merged `TOOLS`
  table actually declares **14** (10 reads + 4 previews) — the wave added
  three status reads beyond the planned 7 and landed 4 previews (one of
  the planned preview surfaces folded into the shared `preview_record`
  handler rather than a separate contract). All 14 declared ids have
  dispatch arms; 13 are invoked by name in tests —
  `preview_record_receipt` shares the invoked `preview_record` path.
  Ledger-accuracy nit only.

## §19.5 manufactured-green scan

- `#[ignore]` markers across `tests-container/tests/`, `tests/`,
  `src/finance/`: **0**.
- `|| true` / `--passWithNoTests` in test scripts or assertions: **0**.
- `sleep(` calls in the finance test surface: **3**, all bounded
  `pg_stat_activity` lock-waiter polls that `panic!`/`assert!` on timeout
  (`finance_authorization.rs`, `finance_commands.rs`, `finance_posting.rs`)
  — they exist to observe a real lock wait, not to hope timing resolves.
- Concurrency is barrier-driven: `finance_harness::barriers::RaceGate` is
  used across 18 test files; `finance_harness::failpoints` provides real
  `pg_terminate_backend` crash injection (`killed_backend_mid_uow…`,
  `crash_mid_delivery_recovers_without_double_send`,
  `terminate_backend_drops_uncommitted_work`).
- `SKIP_DOCKER_TESTS` was **unset** for the container run; the harness
  blocks loudly (`FINANCE-HARNESS-BLOCKED`) if Docker is absent without the
  opt-out env — silent green is impossible. All 358 results are EXECUTED.
- No test file was deleted during the wave
  (`git log --diff-filter=D` on test paths: empty); no commit weakens
  assertions (review-round commits tightened them).
- Module↔registered migration SQL byte-identity checked for all six SME
  migrations (000127 C03, 000128 C04, 000130 C05, 000131 C06, 000132 K03,
  000133 K04): all `diff -q` identical. `schema_diff` (container suite)
  proves the registered SeaORM set reproduces the frozen goldens.
- Zero-gross/no-op edges are typed (`zero_gross_invoice_materializes_as_noop`,
  `zero_gross_credit_note_issues_clean`) — success is never fabricated for
  degenerate input.

## Verdict of the review

No manufactured green. Assertions are exact (verbatim journal strings,
exact counts, lifecycle states, typed error codes), races are barrier-
driven, crash proofs use real backend termination, and negative tests
exist for every gate (approval required, stale bind, balance tie, planted
imbalance, unknown tool, ask-mode preview). The claims in the lane
proposals are borne out by the merged test code.
