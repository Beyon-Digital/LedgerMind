# G02 — SME end-to-end acceptance gate: evidence record

§22.4 structured record. Produced by the independent `integration-review`
lane; the reviewer did not implement any merged code. All commands below
were run by the reviewer on the integration tip, sequentially, one cargo
process at a time. The shared `target/` dir was not touched;
`SKIP_DOCKER_TESTS` was not set.

## Task / revision identifiers

- Task: `G02` (integration-review lane, exclusive resource `integration-gate`)
- Base SHA (handoff baseline): `3e031d4e51cb1d385507b9aae432dee98e39c5ec`
- Integrated SHA reviewed: `e2b3d6342a09655dada6a8ed7957dedb3e3a9d42`
  (`finance-os/integration` tip at checkout; ledger: "G02 ready")
- Contract version: `finance-os-contracts/1.0.0`
  (`docs/finance-os/contracts/v1/contract-version.json`, `status: locked`)
- Reviewer branch: `devin/g02-sme-gate`
- Date: 2026-10-03 (UTC)
- Wave under review (all merged on `finance-os/integration`): C01, C02,
  C03, C04, C05, C06, C07, C08, K01, K02, K03, K04, A01, A02; foundation
  P00–P12 previously ACCEPTED.

## Environment

- OS: Linux (Devin VM), x86_64
- Toolchain: `rustc`/`cargo` 1.97.1 (`8bab26f4f`); node v22.20.0
- DB engine: `postgres:11-alpine` via `testcontainers-modules 0.12.1`
  (`finance_harness`/`common::start_postgres` spawn per test). NB the
  `tests/common/mod.rs` comment still says "PostgreSQL 16" — stale
  comment, already noted at P12.
- Docker: present (`docker info` exit 0, Engine 29.7.2) — container
  results are EXECUTED, none skipped.

## §22.3 required commands — real output

All run from `apps/core`, sequentially, `CARGO_INCREMENTAL=0`.

| # | Command | Exit | Result |
|---|---------|------|--------|
| 1 | `cargo fmt --check` | 0 | Clean — the post-P12 normalization (`1d05e62`) held through this wave |
| 2 | `cargo test` | 0 | **195 passed / 0 failed / 0 ignored** (default suite) |
| 3 | `cargo clippy --all-targets -- -D warnings` | 0 | Clean (only the pre-existing `dsir v0.1.1` future-incompat cargo note — a dependency-level warning, not crate code) |
| 4 | `docker info >/dev/null` | 0 | Engine present — gate precondition for #5 |
| 5 | `cargo test --manifest-path tests-container/Cargo.toml` | 0 | **358 passed / 0 failed / 0 ignored** across 40 test binaries |
| 6 | `cargo clippy --manifest-path tests-container/Cargo.toml --all-targets -- -D warnings` | 0 | Clean |

### Per-binary counts for command 2 (executed, not skipped)

`core_lib` unittests **125/0/0**; `finance_context_values` 25/0/0;
`finance_document_math` 7/0/0; `finance_match_math` (K02 pure suite)
27/0/0; `finance_properties` 5/0/0; `finance_receivables_shim` 1/0/0;
`golden_parity` 2/0/0; `workspaces` 3/0/0. Total 195/0/0.

### Per-binary counts for command 5 (executed, not skipped)

SME wave suites (170 tests — the gate's proof surface; the wave grew the
container suite from 188 at P12 to 358):

| Binary | passed/failed/ignored |
|--------|----------------------|
| finance_parties (C01) | 12/0/0 |
| finance_documents (C02) | 6/0/0 |
| finance_receivables (C03) | 18/0/0 |
| finance_payables (C04) | 17/0/0 |
| finance_settlements (C05) | 13/0/0 |
| finance_corrections (C06) | 14/0/0 |
| finance_delivery (C07) | 11/0/0 |
| finance_sme_reports (C08) | 23/0/0 |
| finance_bank_import (K01) | 14/0/0 |
| finance_reconciliation (K03, incl. K02 engine on real rows) | 11/0/0 |
| finance_provider_payments (K04) | 8/0/0 |
| finance_agent_grounding (A01) | 14/0/0 |
| finance_agent_sme (A02) | 8/0/0 |
| finance_agent_sme_evals (A02) | 1/0/0 |
| finance_agent_sme_support (A02 helpers) | 0/0/0 (support module, no tests by design) |

Foundation suites (re-run on the merged tip — regression surface):
`finance_authorization` 14, `finance_commands` 21, `finance_context` 7,
`finance_evidence` 20, `finance_harness_faults` 3,
`finance_harness_fixtures` 3, `finance_harness_gate` 2,
`finance_harness_race` 3, `finance_harness_replay` 2, `finance_identity` 5,
`finance_identity_provisioning` 7, `finance_jobs` 29,
`finance_migration` 8, `finance_posting` 14, `finance_workflow` 11 —
all 0 failures / 0 ignored.

Pre-existing suites: `commands_integration` 1, `contacts_integration` 1,
`copilot_evals` 1, `copilot_integration` 3, `copilot_runs` 27,
`db_routing` 1, `perf_bench` 1, `reads_integration` 2, `schema_diff` 1,
`vault_integration` 1 — all passed. `schema_diff` proves the registered
SeaORM migrations (including the wave's fold-ins 000122–000133) reproduce
the frozen Alembic-head goldens exactly.

### Existing-clients check (§22.3 — shared contracts changed: `sme.*`
perimeter tools added, additive only)

- `npx turbo run lint --filter=@finops/web` → exit 0
  (`eslint --max-warnings=0`, no cache hit).
- `apps/web` vitest contract suite (`{app,components,lib,src}/**`) →
  **51 files, 276/276 tests passed** — identical count to the P12 gate;
  the GraphQL golden parity (`golden_parity` 2/0/0) confirms the frozen
  client contract is untouched.

## Changed-surface sanity check

`git diff --stat 3e031d4..HEAD` covers the foundation + SME waves; the
SME-wave additions are confined to `docs/finance-os/**`,
`apps/core/src/finance/**` (+ the `copilot/tools.rs` perimeter
registration `48c0e06`), `apps/core/tests*/**`, and
`apps/core/migrations/**`. Registered vs module migration SQL byte-checked
(`diff -q`) for 000127/000128/000130/000131/000132/000133 — identical.
`docs/finance-os/migrations.json` registers all wave migrations;
highest allocated `m20261003_000133`, next free `000134`.

## Limitations

- Journey evidence exercises the domain-command (`uow`) perimeter
  directly and the `sme.*` tools through the REST copilot dispatch —
  dedicated `/api/v2/finance/*` route adapters are not part of this wave
  (see journey-trace.md coverage notes; not a §25 acceptance item).
- Live provider dispatch is intentionally unexercised: the wave ships
  connector contracts + sandbox executor; the live path is proven gated
  on activation approval, not proven live.
- The canonical auth-service issuer path was not exercised here (no auth
  service on this box); tenant/authz behavior is proven in-container via
  the catalog-bound `ResolvedExecutionContext` fixtures.
- `finance_agent_sme_support` compiles as a test binary with 0 tests —
  it is the A02 shared-fixture helper, not a skipped suite.

## Named test anchors (see `journey-trace.md` for the full trace)

`ar_journey_receipts_dedupe_and_reopen` · `ap_journey_payment_allocates` ·
`prepare_approve_release_sandbox_executes` ·
`match_commit_books_payment_and_allocates_in_one_tx` ·
`reimport_same_statement_line_never_double_books` ·
`adjustment_posts_journal_with_evidence_and_dedupes` ·
`close_out_ties_balances_and_resolves_all_lines` ·
`sme_control_tie_out_clean_book` · `sme_money_snapshot_projects_with_sources` ·
`cash_movement_answers_cited_figures_and_deltas` ·
`preview_record_payment_resolves_bill_and_never_executes` ·
`sandbox_dispatch_settles_end_to_end` ·
`live_dispatch_denied_absent_activation_approval` ·
`settlement_feed_lands_deduped_bank_lines_for_recon` ·
`concurrent_allocations_linearize_without_drift`
