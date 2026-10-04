# E08 — Evidence Record (§22.4)

**Task**: E08 — Enterprise backend acceptance gate (independent review lane `integration-review`)
**Base SHA**: `eba66e987528f5f9d53a7ccb62fdf0e0e3771784` — integration tip (`ledger: E07 merged_verified`)
**Integrated SHA**: `5097c72` — decision covers this tip; `eba66e9` was reviewed first (REJECT, B-1) then re-decided after the controller's fix
**Contract version**: handoff.md §14 + §22 + §19.5 + §5.4 (normative acceptance contract)
**Branch**: `devin/e08-enterprise-gate` — allowed paths `docs/finance-os/verification/E08/*` only.
**DB engine**: `postgres:11-alpine` via testcontainers `Postgres::default()` (confirmed live in `docker ps` during runs); Docker Engine 29.7.2 present — no suite skipped for lack of Docker. Note: `tests-container/tests/common/mod.rs` doc comment still says "PostgreSQL 16" — stale comment only, image used is 11-alpine (previously flagged at O06).
**Concurrency rule honored**: all commands run sequentially, `CARGO_INCREMENTAL=0`, one cargo process at a time, shared `target/` dir untouched.

## §22.3 command results (run by this gate on `eba66e9`, in order)

| # | Command (cwd `apps/core`) | Exit | Result |
|---|---|---|---|
| 1 | `CARGO_INCREMENTAL=0 cargo fmt --check` | 0 | clean |
| 2 | `CARGO_INCREMENTAL=0 cargo test` | 0 | **196 passed / 0 failed / 0 ignored** |
| 3 | `CARGO_INCREMENTAL=0 cargo clippy --all-targets -- -D warnings` | 0 | clean (dsir future-incompat note only) |
| 4 | `docker info >/dev/null` | 0 | Docker 29.7.2 up |
| 5 | `CARGO_INCREMENTAL=0 cargo test --manifest-path tests-container/Cargo.toml` | **101** | **568 passed / 1 FAILED / 0 ignored** across 57 test binaries |
| 6 | `CARGO_INCREMENTAL=0 cargo clippy --manifest-path tests-container/Cargo.toml --all-targets -- -D warnings` | 0 | clean |

**Command 5 did not pass on `eba66e9` (v1) → BLOCKING FINDING B-1 (below); RESOLVED at `5097c72` — see the v2 re-verification table.**

## Per-binary container-suite counts (measured this gate, not worker-claimed)

Enterprise wave binaries:

| Binary | pass/fail/ignored |
|---|---|
| finance_fx.rs (E01) | 8/0/0 |
| finance_multibook.rs (E02) | 13/0/0 |
| finance_schedules.rs (E03) | 8/0/0 |
| finance_revenue.rs (E04) | 14/0/0 |
| finance_intercompany.rs (E05) | 10/0/0 (9 `#[tokio::test]` + `intercompany::tests::ddl_is_idempotent` module unit test via `#[path]` shim) |
| finance_consolidation.rs (E06) | 8/0/0 |
| finance_close.rs (E07) | 13/0/0 |
| finance_treasury.rs (X02) | 16/0/0 |
| finance_temporal.rs (X03) | 10/0/0 |

Other green binaries (same run): inventory 15, projects 13, reconciliation 11, jobs 29, procurement 26, procure_to_pay 14, payables 17, receivables 18, settlements 13, posting 14, corrections 14, commands 21, evidence 20, extensions 19, authorization 14, bank_import 14, controls 12, parties 12, workflow 11, delivery 11, sme_reports 23, agent_grounding 14, agent_sme 8, agent_sme_evals 1, agent_sme_support 0, context 7, identity 5, identity_provisioning 7, migration 8, operations 5, documents 6, expenses 8, provider_payments 8, harness_faults 3, harness_fixtures 3, harness_gate 2, harness_race 3, harness_replay 2.

| Binary | pass/fail/ignored |
|---|---|
| schema_diff.rs | **0/1/0 — `seaorm_sets_cover_alembic_head_ddl` FAILED (assert at line 147, exit 101)** |

Executed totals: **568 executed, 1 failed, 0 skipped/ignored** — Docker present, zero tests skipped; the failure is a real assert, not a skip.

## Re-verification run (v2, tip `5097c72`)

After the controller fixed B-1 (`5097c72`, one-line move in `schema_diff.rs`),
the gate re-ran on the new tip:

| Command (cwd `apps/core`) | Exit | Result |
|---|---|---|
| `CARGO_INCREMENTAL=0 cargo fmt --check` | 0 | clean |
| `CARGO_INCREMENTAL=0 cargo test --manifest-path tests-container/Cargo.toml` | 0 | **570 passed / 0 failed / 0 ignored** across **58** binaries |
| `CARGO_INCREMENTAL=0 cargo clippy --manifest-path tests-container/Cargo.toml --all-targets -- -D warnings` | 0 | clean |

Delta vs v1 run: `schema_diff.rs` 0/1/0 → 1/0/0; `vault_integration.rs` ran
1/0/0 (`vault_cross_tenant_denial_and_own_document_success`) — it was never
reached in v1 because cargo stops scheduling test binaries at the first
failure (`schema_diff` was the last binary executed). All other 56 binaries
unchanged.

## Blocking finding B-1 — required suite red on the integration tip (RESOLVED at `5097c72`)

- **What**: `schema_diff::seaorm_sets_cover_alembic_head_ddl` fails deterministically (re-run standalone after the full suite: same assert, `assertion left == right failed` at `tests-container/tests/schema_diff.rs:147`, exit 101).
- **Root cause** (evidence-grade): the test compares the sorted actual fold-in table list (`extra_tables.sort()`) against a hardcoded expected `vec![…]`. In the expected literal, `"tenant_tax_registrations"` sits **after** `"treasury_suggestions"` (line ~383) instead of alphabetically before `"treasury_assumptions"`. `git blame` attributes the 7 `treasury_*` entries to commit `3cef665` ("wire X02: treasury module + migration 000148 + fmt"), which spliced them in ahead of the pre-existing `tenant_tax_registrations` line (added by `0273709`, tax packs), breaking the sorted-literal invariant.
- **Characterization**: a **test-data defect, not a product/schema defect** — the actual migrated schema is complete and correct: both lists contain the identical 237-table set (`left-only: []`, `right-only: []`; `tenant_tax_registrations` sorts to index 226 in actual). No migration or golden fixture is wrong; only the ordering of one entry in a hardcoded assertion list.
- **Why it is nonetheless blocking**: §22.3 requires the container suite to pass; it exits non-zero on the tip. The gate records actual results — a required suite red is not certifiable green, regardless of how trivial the defect is. Per lane rules the gate does not fix code; the defect is reported for controller remediation.
- **Minimal controller fix** (for reference, not applied): move `"tenant_tax_registrations",` from after `"treasury_suggestions",` to before `"treasury_assumptions",` in `apps/core/tests-container/tests/schema_diff.rs`; re-run command 5.
- **Attribution caveat**: `3cef665` is a controller-side *wiring* commit for X02 (message says "wire X02: treasury module + migration 000148 + fmt — schema_diff: +7 treasury_* tables"). X02's lane evidence (`merged_verified`) predates the splice; the wiring commit itself broke the required suite without a post-wire container re-run. This is a controller-process gap, not a lane-evidence fabrication.

## Worker-claimed vs gate-measured

All lane counts verified against actual runs — no inflation:

| Lane | Worker-claimed tests | Gate-measured | Match |
|---|---|---|---|
| E01 fx | 8 | 8 | ✓ |
| E02 multibook | 13 | 13 | ✓ |
| E03 schedules | 8 | 8 | ✓ |
| E04 revenue | 14 | 14 | ✓ |
| E05 intercompany | 10 | 10 | ✓ |
| E06 consolidation | 8 | 8 | ✓ |
| E07 close | 13 | 13 | ✓ |

## Non-blocking ledger nits (recorded, not blocking)

- `docs/finance-os/TASKS.md` rows O06 (line ~64) and E04 (line ~68) still read `planned` although progress.json and the ledger commits show `merged_verified` — ledger bookkeeping drift only.
- `tests-container/tests/common/mod.rs` doc comment "PostgreSQL 16" vs actual `postgres:11-alpine` — stale comment (also noted at O06).

## Limitations (§22.4)

- The v1 (REJECT) suite result is for SHA `eba66e9`; the ACCEPT re-verification ran on `5097c72` — further tip moves require re-running command 5 before relying on this record.
- On `5097c72` the gate re-ran fmt, the full container suite, and container clippy (the commands that compile or lint the changed file); `cargo test` (default suite, 196/0/0) and core clippy do not compile tests-container files and were carried forward from the `eba66e9` run — the B-1 commit touched only `schema_diff.rs`.
- The container suite was run twice in full (v1 + v2); `schema_diff` was additionally re-run standalone in v1 to confirm determinism (same failure).
- No code, golden fixtures, or migration files were modified; B-1's characterization is from `git blame`, the assert output, and a set-difference check — not from changing anything.
- This gate certifies technical suite/journey evidence only — it is **not** a certification of IFRS/GAAP compliance (§14).
