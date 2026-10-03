# O06 — Operational finance acceptance gate: evidence record

§22.4 structured record. Produced by the independent `integration-review`
lane; the reviewer did not implement any merged code. All commands below
were run by the reviewer on the integration tip, sequentially, one cargo
process at a time. The shared `target/` dir was not touched;
`SKIP_DOCKER_TESTS` was not set.

## Task / revision identifiers

- Task: `O06` (integration-review lane, exclusive resource
  `integration-gate`)
- Base SHA (handoff baseline): `3e031d4e51cb1d385507b9aae432dee98e39c5ec`
- Integrated SHA reviewed: `f889721dabec412dd10ad410fa5f28e31ff5b905`
  (`finance-os/integration` tip at checkout)
- Contract version: `finance-os-contracts/1.0.0`
  (`docs/finance-os/contracts/v1/contract-version.json`,
  `status: locked`)
- Reviewer branch: `devin/o06-ops-gate`
- Date: 2026-10-03 (UTC)
- Wave under review (all merged on `finance-os/integration`):
  O01 expenses (d370587, PR #88), O02 procurement (d5b0619, PR #89),
  O03 inventory (70b22e7, PR #90), O04 matching (287cfe8, PR #95),
  O05 projects (766b1ad, PR #93). Everything below G02 remains accepted.

## Environment

- OS: Linux (Devin VM), x86_64
- Toolchain: `rustc`/`cargo` 1.97.1 (`8bab26f4f` / `c980f4866`)
- DB engine: `postgres:11-alpine` via `testcontainers-modules 0.12.1`
  (`Postgres::default()` spawned per fixture). NB O01's own evidence.md
  cites `postgres:17` — stale claim; every lane including O01 runs on
  the harness default, 11-alpine.
- Docker: present (`docker info` exit 0, Engine 29.7.2) — container
  results are EXECUTED, none skipped.
- Suite window: 22:46:54 → 22:58:59 UTC (~12 min — snapshot-warmed
  cargo registry; not the 25–45 min cold path).

## §22.3 required commands — real output

All run from `apps/core`, sequentially, `CARGO_INCREMENTAL=0`.

| # | Command | Exit | Result |
|---|---------|------|--------|
| 1 | `cargo fmt --check` | 0 | Clean |
| 2 | `cargo test` | 0 | **196 passed / 0 failed / 0 ignored** (default suite) |
| 3 | `cargo clippy --all-targets -- -D warnings` | 0 | Clean (only the pre-existing `dsir v0.1.1` future-incompat cargo note — dependency-level, not crate code) |
| 4 | `docker info >/dev/null` | 0 | Engine present — gate precondition for #5 |
| 5 | `cargo test --manifest-path tests-container/Cargo.toml` | 0 | **485 passed / 0 failed / 0 ignored** across 51 test binaries — every binary EXECUTED, none skipped |
| 6 | `cargo clippy --manifest-path tests-container/Cargo.toml --all-targets -- -D warnings` | 0 | Clean |

### Per-binary counts for command 2 (executed, not skipped)

`core_lib` unittests **126/0/0**; `core` bin unittests 0/0/0;
`finance_context_values` 25/0/0; `finance_document_math` 7/0/0;
`finance_match_math` 27/0/0; `finance_properties` 5/0/0;
`finance_receivables_shim` 1/0/0; `golden_parity` 2/0/0;
`workspaces` 3/0/0; doc-tests 0/0/0. Total **196/0/0**
(G02 recorded 195 — the wave added one `core_lib` unit test).

### Per-binary counts for command 5 (executed, not skipped)

Operational wave suites — the gate's proof surface (counts independently
verified against each lane's claimed totals):

| Binary | passed/failed/ignored | Lane claim |
|--------|----------------------|------------|
| finance_expenses (O01) | 8/0/0 | matches O01 evidence |
| finance_procurement (O02) | 26/0/0 | matches O02 evidence |
| finance_inventory (O03) | 15/0/0 | matches O03 evidence |
| finance_procure_to_pay (O04) | 14/0/0 | matches O04 evidence |
| finance_projects (O05) | 13/0/0 | matches O05 evidence |

Prior-wave + foundation suites (re-run on the merged tip — regression
surface): `finance_parties` 12, `finance_documents` 6,
`finance_receivables` 18, `finance_payables` 17, `finance_settlements`
13, `finance_corrections` 14, `finance_delivery` 11,
`finance_sme_reports` 23, `finance_bank_import` 14,
`finance_reconciliation` 11, `finance_provider_payments` 8,
`finance_agent_grounding` 14, `finance_agent_sme` 8,
`finance_agent_sme_evals` 1, `finance_agent_sme_support` 0 (helpers),
`finance_fx` 8, `finance_consolidation` 8, `finance_intercompany` 10,
`finance_multibook` 13, `finance_controls` 12, `finance_evidence` 20.

Foundation suites: `finance_authorization` 14, `finance_commands` 21,
`finance_context` 7, `finance_harness_faults` 3,
`finance_harness_fixtures` 3, `finance_harness_gate` 2,
`finance_harness_race` 3, `finance_harness_replay` 2,
`finance_identity` 5, `finance_identity_provisioning` 7,
`finance_jobs` 29, `finance_migration` 8, `finance_posting` 14,
`finance_workflow` 11 — all 0 failures / 0 ignored.

Pre-existing suites: `commands_integration` 1, `contacts_integration` 1,
`copilot_evals` 1, `copilot_integration` 3, `copilot_runs` 27,
`db_routing` 1, `perf_bench` 1, `reads_integration` 2, `schema_diff` 1,
`vault_integration` 1, `core_container_tests` lib 0 — all passed.
`schema_diff` proves the registered SeaORM migrations (including the
wave's fold-ins 000135/136/137/140/141) reproduce the frozen
Alembic-head goldens exactly.

## Changed-surface sanity check

`git diff --stat 3e031d4..HEAD` covers the foundation + SME + ops waves;
the ops-wave additions are confined to `docs/finance-os/**`,
`apps/core/src/finance/{expenses,procurement,inventory,projects}/**`,
`apps/core/tests-container/tests/finance_{expenses,procurement,
inventory,procure_to_pay,projects}.rs`, and
`apps/core/migrations/**`. Registered vs module migration SQL
byte-checked (`cmp`) for 000135/000136/000137/000140/000141 — all
identical to the lanes' `TENANT_DDL` sources. `finance_procure_to_pay`'s
test shim is a re-export (`#[path]` include), not a copy — confirmed by
diff.

## Limitations

- Journey evidence exercises the domain-command (`uow`) perimeter
  directly; REST route adapters for the ops lanes are not part of this
  wave (not a §13 acceptance item).
- Two journey links are covered-by-composition rather than literal
  (AP-side bank-line match; `record_payment`→`mark_paid` wire) — named
  honestly in `journey-trace.md` and `decision.md` O-1/O-2.
- `procurement.po.mark_paid` is a tracking counter (proc_budgets
  invoiced→paid + link refs), not a money event — its
  settlements-adapter call site is unwired in merged code (observation
  O-1).
- The canonical auth-service issuer path was not exercised (no auth
  service on this box); tenant/authz behavior is proven in-container via
  `ResolvedExecutionContext` fixtures.
- `finance_agent_sme_support` compiles with 0 tests — it is the A02
  shared-fixture helper, not a skipped suite.

## Named test anchors (see `journey-trace.md` for the full trace)

`approved_claim_posts_exactly_one_payable` ·
`rejected_claim_never_touches_the_ledger` ·
`concurrent_posts_commit_single_payable` ·
`policy_deny_is_recorded_and_never_posts` ·
`personal_and_card_paid_lines_split` ·
`posted_claim_voids_through_correction_lifecycle` ·
`racing_requisitions_cannot_both_commit` ·
`po_approval_produces_zero_ledger_effect` ·
`partial_receipt_and_bill_states_tracked` ·
`cancellation_releases_only_outstanding` ·
`over_receipt_parks_then_decision` · `mark_paid_bounded_by_billed` ·
`weighted_average_layer_math_exact` ·
`failed_issue_rolls_back_stock_and_ledger` ·
`receive_stock_folds_goods_and_binds_source` ·
`inventory_ap_tie_out_agrees` ·
`outside_price_tolerance_parks_then_approves` ·
`over_receipt_breach_frees_only_after_approval` ·
`racing_commitments_cannot_overspend_hard_budget` ·
`retried_occurrence_generates_no_duplicate_invoice` ·
`template_change_applies_prospectively` ·
`approval_intent_occurrence_creates_bound_approval` ·
`pnl_separates_posted_committed_forecast` ·
`missed_occurrences_visible_and_repairable` ·
`wip_evaluation_and_gated_recognition` ·
`killed_backend_mid_uow_leaves_nothing_and_recovery_is_truthful`
