# HC01 evidence — real-DB / mounted-server / worker verification gates

Task: `HC01` (lane `verification`, acceptance `HC-T24`)
Spec: HANDOFF §5 — "Build the mounted-server and real-PostgreSQL regression
harness before enabling new paths. CI must fail when DB/Docker is unavailable
or required tests skip; `SKIP_DOCKER_TESTS=0` is not safe because some
helpers test presence. Assert counts and infrastructure, not only process
exit code."

## What changed

| Path | Change |
|---|---|
| `apps/core/tests-container/tests/common/mod.rs` | Added `docker_tests_disabled()` — value-aware opt-out: only `1/true/yes/on` skips; `=0`, `=false`, empty all **run**. |
| `apps/core/tests-container/tests/*.rs` (46 files) | Replaced `std::env::var("SKIP_DOCKER_TESTS").is_ok()` presence checks (59 call sites) with `common::docker_tests_disabled()`. |
| `apps/core/tests-container/tests/finance_harness/docker.rs` | `require_docker`/`gate_decision` now read `crate::common::docker_tests_disabled()` — same value-aware semantics for the mandatory harness gate. |
| `apps/core/tests-container/tests/infrastructure_gate.rs` (new, 4 tests) | `docker_engine_present` (`docker info` probe → hard fail, not skip); `opt_out_requires_explicit_truthy` (8-value truth table); `ci_evidence_forbids_skip_opt_out` (CI=true + opt-out → fail); `mounted_server_surface` (real `app_router_with` on real PG: `/health` 200, `/api/v1/accounts` 401 unauth, GraphQL in-envelope auth errors not HTTP 401, CORS preflight allowlist asserted verbatim incl. LM-PAR-07 absences `last-event-id`/`idempotency-key`/`PUT`). |
| `scripts/run-suite-counted.py` (new) | Counts-not-exit-code runner: parses every `test result:` line, asserts `executed >= min`, `failed == 0`, `ignored <= max`, finite `--timeout-seconds`; emits `FINANCE-GATE-{PASS,BLOCKED,FAILED}` verdicts. |
| `.github/workflows/rust-release.yml` | New `container-tests` job (real-DB suite via the counted wrapper, `--min-executed 500 --max-ignored 0`, `SKIP_DOCKER_TESTS` asserted unset, `docker info` preflight, `timeout-minutes: 120`). `build` job gains `cargo fmt --check`, counted default-suite run (`--min-executed 100 --max-ignored 0`), `timeout-minutes: 60`. `publish` now `needs: [build, container-tests]` — the committed Linux artifact only ships when BOTH suites accept the same SHA. |
| `.github/workflows/desktop-release.yml` | `bundle` job: `timeout-minutes: 120`, full-history checkout, and a release-lineage gate — `git merge-base --is-ancestor HEAD origin/main` must hold, so `desktop-v*` tags can only ship commits accepted on main. |

## Verified results

| Check | Command | Result |
|---|---|---|
| Gate suite compiles | `CARGO_INCREMENTAL=0 cargo check --manifest-path tests-container/Cargo.toml --tests` | PASS (36.8s, 0 errors) |
| Gate tests execute | `cargo test --manifest-path tests-container/Cargo.toml --test infrastructure_gate` | PASS 4/0/0 in 4.2s (real PG container + real router) |
| Counted wrapper PASS path | `run-suite-counted.py --min-executed 4 --max-ignored 0 -- cargo test … --test infrastructure_gate` | `suites=1 executed=4 ignored=0` → `FINANCE-GATE-PASS` |
| Counted wrapper BLOCKED path | `run-suite-counted.py --min-executed 9999 -- …` | `FINANCE-GATE-BLOCKED executed=4 < required min_executed=9999` (nonzero exit) |
| Clippy | `cargo clippy --locked --manifest-path tests-container/Cargo.toml --all-targets -- -D warnings` | clean |
| Format | `cargo fmt --manifest-path tests-container/Cargo.toml -- --check` + `cargo fmt -- --check` | clean |

| Container suite (counted) | `run-suite-counted.py --min-executed 500 --max-ignored 0 --timeout-seconds 5400 -- cargo test --locked --manifest-path tests-container/Cargo.toml` | **suites=63 executed=597 (passed=597 failed=0) ignored=0, 524s → FINANCE-GATE-PASS** (matches HC00 baseline 593 + 4 new gate tests) |
| Default suite (counted) | `run-suite-counted.py --min-executed 100 --max-ignored 0 --timeout-seconds 2400 -- cargo test --locked` | **suites=10 executed=197 (passed=197 failed=0) ignored=0, 63s → FINANCE-GATE-PASS** |

`harness_boots_real_db` = the counted container run above (real PG via
testcontainers on Docker 29.7.2; zero ignored on an evidence run);
`skip_guard_fails_closed` = `opt_out_requires_explicit_truthy` +
`ci_evidence_forbids_skip_opt_out` + 59 presence-check removals;
`ci_requires_integration` = `container-tests` required job + `publish`
`needs: [build, container-tests]` + desktop-release main-ancestry gate.

## Notes / residual risk

- `--min-executed` floors (100 default / 500 container) sit ~50–80% below the
  HC00 baselines (197 / 593): they catch a total-skip regression without
  false-failing on legitimate test growth/removal. Tighten toward the exact
  floor once counts stabilize.
- The pre-existing `docker info` env assertion in the new CI job uses the
  runner's daemon; testcontainers still self-reports engine health per test.
- No `mod common;`-less file referenced the helper; `cargo check --tests` and
  clippy `-D warnings` both pass on the refactored surface.
