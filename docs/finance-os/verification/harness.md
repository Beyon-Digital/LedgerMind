# finance-test-harness — real-DB race/replay/fault-injection harness (P02)

Worker-facing harness for Finance OS verification lanes. Lives under
`apps/core/tests-container/tests/finance_harness/` as a shared module
compiled into each `finance_harness_*` test binary; pure-contract property
checks live in `apps/core/tests/finance_properties.rs`.

Everything below runs against **real PostgreSQL via testcontainers** — no
mock repositories, no live provider calls. Handoff §22.2 governs: explicit
barriers/hook points only, never timing sleeps.

## The No-Docker gate (`docker.rs`)

`require_docker(test_name)` must be the first call of every Docker-backed
finance proof (via `FinanceHarness::boot`):

- `docker info` fails → `FINANCE-HARNESS-BLOCKED` panic. A missing engine on
  a mandatory financial integration job is a failure, never a green skip
  (handoff §1.1: a skipped suite is BLOCKED, not PASS).
- `SKIP_DOCKER_TESTS` set → annotated `FINANCE-HARNESS-SKIPPED` return;
  reserved for local non-evidence runs only.
- `docker_probe()` probes the engine the same way `docker info` does; the
  decision table is unit-tested in `finance_harness_gate.rs`.

## Fixtures (`fixtures.rs`)

`FinanceHarness::boot(name)` → per-test container + `Arc<DbRegistry>` +
`bootstrap()` at head. Run-scoped names (`fin_cat_<hex>` / `fin_pool_<hex>`
databases, `fin_t_*` / `fin_u_*` / `fin_silo_*` schemas) keep fixtures unique
and isolated inside one container; containers are destroyed on drop, so no
customer data survives a run.

- `pool_tenant(label)` — `STARTUP_POOL` tenant provisioned through the real
  `provision_startup_pool_tenant` (catalog row → schema → tenant_template).
- `silo_tenant(label)` — `ENTERPRISE_SILO` tenant: own database, template
  applied into `public`, routed by `db_connection_string`.
- `unprovisioned_tenant(label)` — deliberately broken fixture (catalog row +
  `PROVISIONING`, no schema). Proves broken state surfaces as a real error,
  never a vacuous pass.
- `teardown_tenant(fixture)` — drops the catalog row and the schema; the
  repeatable-fixture contract is provable, not just implicit.
- `scoped(fixture, f)` — `resolve_target` → `with_tenant_connection`, the
  production routing path (commit on `Ok`, rollback on `Err`).
- `begin_tx(fixture)` → `HarnessTx` — one transaction on **one dedicated
  backend** (required for `pg_backend_pid` failpoints and lock semantics);
  pool transactions carry `SET LOCAL search_path`, silo transactions run on
  the dedicated silo connection.

## Deterministic hooks (`barriers.rs`, `staged.rs`, `failpoints.rs`)

- `RaceGate(n)` — `tokio::sync::Barrier` release gate. All participants park
  at a hook point and release simultaneously; the contested interleave is
  structural, not schedulural luck.
- `run_staged_commit_race(harness, fixture, specs, expect_head)` — replicates
  `ledger::commit`'s exact statement sequence (execution-identity dedupe read
  → `COALESCE(MAX(version),0)` head read → event INSERT) on independent
  `HarnessTx` backends, with a `RaceGate` between head read and INSERT.
  `expect_head` asserts every participant's observed head — the staging is
  provable because all reads precede the barrier release. Losers surface
  `StageOutcome::UniqueViolation` (raw `23505` evidence; `commit` translates
  it into the version-conflict outcome).
- `terminate_backend(admin, pid)` — `pg_terminate_backend`, the crash
  failpoint: uncommitted work vanishes atomically.
- `set_lock_timeout_ms` / `set_deadlock_timeout_ms` — `SET LOCAL` knobs for
  deterministic `55P03`/`40P01` proofs.
- `classify(DbErr) -> PgErrorKind` — SQLSTATE-class mapping
  (`UniqueViolation`, `LockNotAvailable`, `DeadlockDetected`,
  `SerializationFailure`, `ConnectionKilled`, `Other`) so tests match on
  error classes, not message strings.

## Assertions (`assertions.rs`)

`RowSet` = ordered row texts (`SELECT t::text ORDER BY 1`) + an `exists`
flag. Tables that do not exist yet snapshot as `exists: false` — a contract
table silently appearing/disappearing is itself a diff (FIN-018).

- `snapshot_balances` — `account_number | current_balance | entries-count`.
- `snapshot_events` — the event stream as versioned history.
- `snapshot_receipts` — `command_receipts`, `command_effects` (optional).
- `snapshot_outbox` — `outbox_events`, `outbox_deliveries` (optional).
- `snapshot_financial_state` — one-call headline surface; pair with
  `assert_state_unchanged(before, after)` for the headline "unchanged"
  invariant around any contested operation.
- `assert_unchanged(before, after, what)` — row-level diff panic.
- `scoped_rows(conn, schema, table)` — read through `SET LOCAL
  search_path`, the same resolution routed queries take (isolation proofs).

## Payloads (`payloads.rs`)

`journal_commit` / `account_commit` build `CommitCommand`s with
wire-contract payloads (string amounts verbatim, balanced lines).

## Proof coverage shipped with the harness

| Target | Proves |
|---|---|
| `finance_harness_gate.rs` | Gate decision table; probe ≡ `docker info`. |
| `finance_harness_fixtures.rs` | Pool + silo provisioning round-trips, cross-tenant invisibility via scoped reads, teardown leaves nothing, **broken fixture fails loudly**. |
| `finance_harness_race.rs` | Staged race: exactly one winner per round ×3 rounds on pool + once on silo; end-to-end `ledger::commit` race: one success, all losers version-conflict, one event, correct balances. |
| `finance_harness_replay.rs` | `execution_id` dedupe returns the prior version with no rewrite (across stale/arbitrary versions); stale-version replay is a clean conflict; state snapshots unchanged. |
| `finance_harness_faults.rs` | Backend kill drops uncommitted work; deterministically blocked lock → `55P03`; barrier-built lock cycle → exactly one `40P01` victim. |
| `finance_properties.rs` | `expected_version` domain; fixture-name identifier grammar; `CommitOutcome` shape contracts. |

## Rules for harness consumers

- First call is always `FinanceHarness::boot` (the gate lives inside).
- No `sleep`/`tokio::time::sleep` anywhere in a proof — stage with
  `RaceGate`, `expect_head`, or sequenced single-task transactions.
- Race assertions count outcomes (`Committed`/`UniqueViolation`/`Failed`);
  never assert a specific participant won — only the aggregate property.
- New contract tables land via `snapshot_table_optional` so their arrival is
  itself asserted.
