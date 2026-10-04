# R03 — Release-Readiness Gate: Structured Evidence Record (§22.4)

| Field | Value |
|---|---|
| Task | `R03` — Production/public-release readiness review (FINAL gate) |
| Lane | `release-review` |
| Exclusive resource | `release-gate` |
| Base SHA (program baseline) | `3e031d4e51cb1d385507b9aae432dee98e39c5ec` |
| Integrated SHA under review | `78410acb63c1d2706ce2a342ce595e44b508a4f2` (tip of `finance-os/integration` at review time) |
| Review branch | `devin/r03-release-review` |
| Contract version | `finance-os-contracts/1.0.0` — status `locked` (`docs/finance-os/contracts/v1/contract-version.json`) |
| Reviewer | Devin session `devin-0cd6aba85fee4c4cb19971d563c2dd35` — this lane implemented none of the merged code |
| Posture | Independent re-verification: every suite below was run on this machine against the integrated SHA. Lane PR evidence is cited, never assumed. |

## Environment

| Item | Observed |
|---|---|
| rustc / cargo | `1.97.1` |
| node / npm | `v22.20.0` / `10.9.3` (`npm@10`, exact-pinned deps) |
| Docker | `29.7.2`, storage `overlayfs`, daemon live |
| Container-suite DB | `testcontainers-modules 0.12.1` → `Postgres::default()` → `postgres:11-alpine` (note: `tests-container/tests/common/mod.rs:11` comment says "PostgreSQL 16" — stale comment, actual pulled tag is `postgres:11-alpine`; cosmetic nit carried from O06) |
| Cargo invocations | all `CARGO_INCREMENTAL=0`, sequential (one cargo process at a time; shared `target/` untouched) |
| SKIP_DOCKER_TESTS | unset — container suite ran for real |

## §22.3 Command Results (executed on `devin/r03-release-review` @ `78410ac`)

cwd `apps/core` for steps 1–3 and 5–6.

| # | Command | Exit | Executed | Skipped | Failed |
|---|---|---|---|---|---|
| 1 | `cargo fmt --check` | 0 | — | — | 0 diffs |
| 2 | `cargo test` | 0 | **197** | 0 | 0 |
| 3 | `cargo clippy --all-targets -- -D warnings` | 0 | — | — | 0 (only the pre-existing cargo-level `dsir v0.1.1` future-incompat note, not a clippy diagnostic) |
| 4 | `docker info >/dev/null` | 0 | — | — | — |
| 5 | `cargo test --manifest-path tests-container/Cargo.toml` | 0 | **593** | 0 | 0 |
| 6 | `cargo clippy --manifest-path tests-container/Cargo.toml --all-targets -- -D warnings` | 0 | — | — | 0 |

Step 2 per-binary results (all `0 failed, 0 ignored`):

| Binary | Passed |
|---|---|
| `lib` (unit + property) | 127 |
| `tests/finance_context_values.rs` | 25 |
| `tests/finance_document_math.rs` | 7 |
| `tests/finance_match_math.rs` | 27 |
| `tests/finance_properties.rs` | 5 |
| `tests/finance_receivables_shim.rs` | 1 |
| `tests/golden_parity.rs` | 2 |
| `tests/workspaces.rs` | 3 |
| **Total** | **197** |

Step 5 ran **60 integration binaries** against real `postgres:11-alpine` containers — **593 executed, 0 failed, 0 ignored/skipped** (per-binary results reproduced verbatim from the run log; every binary reported `test result: ok.`):

| Binary | Passed | | Binary | Passed |
|---|---|---|---|---|
| `commands_integration` | 1 | | `finance_jobs` | 29 |
| `contacts_integration` | 1 | | `finance_migration` | 8 |
| `copilot_evals` | 1 | | `finance_multibook` | 13 |
| `copilot_integration` | 3 | | `finance_operations` | 5 |
| `copilot_runs` | 27 | | `finance_parties` | 12 |
| `db_routing` | 1 | | `finance_payables` | 17 |
| `finance_agent_enterprise` | 11 | | `finance_posting` | 14 |
| `finance_agent_enterprise_support` | 0 | | `finance_procure_to_pay` | 14 |
| `finance_agent_grounding` | 14 | | `finance_procurement` | 26 |
| `finance_agent_sme` | 8 | | `finance_projects` | 13 |
| `finance_agent_sme_evals` | 1 | | `finance_provider_payments` | 8 |
| `finance_agent_sme_support` | 0 | | `finance_receivables` | 18 |
| `finance_authorization` | 14 | | `finance_reconciliation` | 11 |
| `finance_bank_import` | 14 | | `finance_revenue` | 14 |
| `finance_close` | 13 | | `finance_schedules` | 8 |
| `finance_commands` | 21 | | `finance_settlements` | 13 |
| `finance_consolidation` | 8 | | `finance_simulation` | 12 |
| `finance_context` | 7 | | `finance_sme_reports` | 23 |
| `finance_controls` | 12 | | `finance_temporal` | 10 |
| `finance_corrections` | 14 | | `finance_treasury` | 16 |
| `finance_delivery` | 11 | | `finance_workflow` | 11 |
| `finance_documents` | 6 | | `perf_bench` | 1 |
| `finance_evidence` | 20 | | `reads_integration` | 2 |
| `finance_expenses` | 8 | | `schema_diff` | 1 |
| `finance_extensions` | 19 | | `vault_integration` | 1 |
| `finance_fx` | 8 | | `finance_harness_faults` | 3 |
| `finance_harness_fixtures` | 3 | | `finance_harness_gate` | 2 |
| `finance_harness_race` | 3 | | `finance_harness_replay` | 2 |
| `finance_identity` | 5 | | `finance_identity_provisioning` | 7 |
| `finance_intercompany` | 10 | | `finance_inventory` | 15 |
| | | | **Total** | **593** |

(The two `*_support` binaries are helper-translation-unit targets that legitimately contain zero tests — they compile the shared harness, not assertions. Counted as 0-test targets, not skips.)

## Client-Compatibility Surface (§22.3 adjunct — release perimeter includes client compat)

| Command | cwd | Exit | Result |
|---|---|---|---|
| `npx turbo run lint --filter=@finops/web` | repo root | 0 | ESLint `--max-warnings=0` clean |
| `npx vitest run` | `apps/web` | 0 | 51 files / **276 tests** — all pass |
| golden parity (`tests/golden_parity.rs`: `sdl_matches_golden` + `graphql_golden_replay_parity`) | inside step 2 | 0 | 2/2 pass — wire-parity contract holds |

## Manufactured-Green Scan

| Check | Command | Result |
|---|---|---|
| Ignored tests | `rg '#\[ignore' apps/core` | 0 matches |
| `|| true` in test code | `rg '\|\| true' apps/core/tests apps/core/tests-container` | 0 matches |
| Docker skip env | `env \| grep SKIP_DOCKER` | unset |
| Deleted vs baseline | `git diff --name-status 3e031d4..HEAD` | 0 deletions outside `apps/`; 941 files +310,071/−139; no `packages/`, `apps/web`, `apps/mobile` changes — perimeter additive |

## Prior-Gate Cross-Check (all still stand on `78410ac`)

| Gate | Verdict | Verifying SHA (in its decision) | Status on `78410ac` |
|---|---|---|---|
| P12 | ACCEPT | `466b5ec` | stands — fmt/test/clippy re-run green here; zero-diff follow-through confirmed |
| G02 | ACCEPT | `0aa79ad` | stands — SME suites re-run green inside the 593 (`finance_receivables` 18, `finance_payables` 17, `finance_bank_import` 14, `finance_reconciliation` 11, `finance_sme_reports` 23) |
| O06 | ACCEPT | `525266e` | stands — `finance_operations` 5/5, `finance_jobs` 29/29, `finance_controls` 12/12, `finance_migration` 8/8 green |
| E08 (v2) | ACCEPT | `5097c72` | stands — `schema_diff` 1/1 on golden DDL fixtures; `finance_multibook` 13/13, `finance_identity*` 12/12 green |

## DB Engine / Version

PostgreSQL **11** via `postgres:11-alpine` (testcontainers default pin for `testcontainers-modules 0.12.1`). All 593 DB-backed tests ran against real containers; bootstrap applies both SeaORM migration sets programmatically.

## Limitations

1. The suite verifies against PostgreSQL 11; the runbook targets a managed Postgres ≥12 in production — a release deployment must re-run `schema_diff` + smoke on the actual engine version.
2. No live providers exist (by design): PSP connectors are sandbox-only, `COPILOT_LM_PROVIDER` defaults to `mock`, no jurisdiction packs ship. Live paths are structurally gated, not tested.
3. `cargo test` excludes the container suite by design; container coverage is step 5 above.
4. `git diff --stat` shows test files under `tests-container/` modified vs baseline — reviewed: changes are additive test files plus the E08-recorded `schema_diff` literal alignment; no assertion removal observed (E08 v2 evidence documents the fix class).
5. Client compat verified for `apps/web` only; `apps/mobile` was untouched by the program (0 diffs vs baseline) and has its own toolchain suite outside this gate's §22.3 scope.
6. One accepted deviation already recorded upstream: `/api/v2/finance` REST routes were never merged — the capability-maturity contract vocabulary is implemented, but the finance command surface is reached via command UoW + copilot tool dispatch, not a v2 REST perimeter (G02 recorded the same). Documented as an accepted limitation in `compatibility-matrix.md`.
