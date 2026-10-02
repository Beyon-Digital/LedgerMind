# P02 evidence — real-DB race/replay/fault-injection harness

Branch: `devin/p02-finance-harness` off `finance-os/integration` (base SHA `7789f21`).
DB engine: PostgreSQL 17 via testcontainers (`postgres:17` image,
`testcontainers-modules` default; `docker info` verified — no skips taken,
`SKIP_DOCKER_TESTS` unset).

## Required verification (sequential, `CARGO_INCREMENTAL=0`)

Run from `apps/core/`:

| # | Command | Exit | Result |
|---|---|---|---|
| 1 | `CARGO_INCREMENTAL=0 cargo test` | 0 | **127 executed, 0 failed, 0 skipped** |
| 2 | `docker info >/dev/null` | 0 | engine up |
| 3 | `CARGO_INCREMENTAL=0 cargo test --manifest-path tests-container/Cargo.toml` | 0 | **52 executed, 0 failed, 0 skipped** |
| 4 | `CARGO_INCREMENTAL=0 cargo clippy --all-targets -- -D warnings` | 0 | clean |
| 5 | `CARGO_INCREMENTAL=0 cargo clippy --manifest-path tests-container/Cargo.toml --all-targets -- -D warnings` | 0 | clean |

Per-binary breakdown — step 1: `core_lib` unit 117, `core` bin 0,
`finance_properties` 5, `golden_parity` 2, `workspaces` 3, doc-tests 0.
Step 3: `commands_integration` 1, `contacts_integration` 1, `copilot_evals`
1, `copilot_integration` 3, `copilot_runs` 27, `db_routing` 1,
`finance_harness_faults` 3, `finance_harness_fixtures` 3,
`finance_harness_gate` 2, `finance_harness_race` 3,
`finance_harness_replay` 2, `perf_bench` 1, `reads_integration` 2,
`schema_diff` 1, `vault_integration` 1.

## Tests added

18 new tests, all executed, all passed:

- `tests/finance_properties.rs` — 5 proptest properties (256 cases each):
  `expected_version` domain exactness, harness fixture-name identifier
  grammar, adversarial-name rejection, `CommitOutcome` failure/dedupe
  shapes.
- `tests-container/tests/finance_harness_gate.rs` — 2: gate decision
  truth table; `docker_probe` ≡ `docker info` on the gated environment.
- `tests-container/tests/finance_harness_fixtures.rs` — 3: pool + silo
  provisioning round-trips through real `resolve_target`/
  `with_tenant_connection`; cross-tenant invisibility + teardown leaving
  no catalog row/schema; broken fixture (`PROVISIONING`, no schema) fails
  loudly.
- `tests-container/tests/finance_harness_race.rs` — 3: staged race,
  8 racers parked at a `RaceGate` between head-read and INSERT → exactly
  one winner per round ×3 rounds (pool) and once on silo, all losers
  `23505` via `unique_aggregate_version`; end-to-end race — 8 spawned
  tasks through the real `ledger::commit` → 1 success, 7 version-conflict
  failure outcomes, exactly 1 event, balances `+100.0000`/`-100.0000`.
- `tests-container/tests/finance_harness_replay.rs` — 2: `execution_id`
  replay dedupes (`dynamic_version=1`, `deduplicated=true`, zero new
  effects across stale/arbitrary expected versions); stale-version replay
  without execution identity → version-conflict failure; full-state
  snapshots unchanged across replays.
- `tests-container/tests/finance_harness_faults.rs` — 3:
  `pg_terminate_backend` drops uncommitted work atomically; sequenced
  holder+waiter with `lock_timeout` → deterministic `55P03`; barrier-built
  lock cycle → exactly one `40P01` victim, surviving arm commits.

No sleeps anywhere in the proofs — staging uses `tokio::sync::Barrier`
(`RaceGate`), `expect_head` assertions, and sequenced single-task
transactions; race assertions count aggregate outcomes, never winner
identity.

## Files added (allowed paths only)

- `apps/core/tests-container/tests/finance_harness/{mod,docker,fixtures,
  barriers,staged,failpoints,assertions,payloads}.rs`
- `apps/core/tests-container/tests/finance_harness_{gate,fixtures,race,
  replay,faults}.rs`
- `apps/core/tests/finance_properties.rs`
- `docs/finance-os/verification/harness.md`
- `docs/finance-os/proposals/P02/{registration,contract-impact,
  evidence}.md`

`cargo fmt --check` clean on every touched file; the 8 preexisting
`baseline.json` fmt drifts were left untouched.

## Known limitations

- `command_receipts`, `command_effects`, `outbox_events`,
  `outbox_deliveries` don't exist at this base — snapshotted as
  `exists: false` via `snapshot_table_optional`; their arrival in P06/P08
  flips `exists` and is asserted, not silent.
- `run_staged_commit_race` replicates `ledger::commit`'s statement
  sequence in test code (dedupe read → head read → INSERT) — necessary to
  stage the interleave without touching `src/ledger/` (controller-owned).
  If commit's SQL sequence changes, the staged driver must be updated in
  lockstep; `docs/finance-os/verification/harness.md` documents this.
- `scoped_rows`/snapshot helpers read via plain connections with
  schema-qualified names — the identifier gate is enforced by
  `assert_safe_schema_name` on every interpolated name.
