# R01 evidence — self-hosted/local operational and recovery readiness

All commands run on `devin/r01-operations` (branched off
`finance-os/integration` at `d01f011` "E04 merged_verified — 42/51").
Environment: Docker 29.7.2, PostgreSQL `postgres:11-alpine` via
testcontainers-modules 0.12.1 (`Postgres::default()`),
`CARGO_INCREMENTAL=0` for every invocation, one cargo process at a time,
`SKIP_DOCKER_TESTS` unset (suite runs, never skips).

## Deliverables

- `docs/finance-os/operations/backup-restore.md`
- `docs/finance-os/operations/drain-restart-health.md`
- `docs/finance-os/operations/deployment-runbook.md`
- `docs/finance-os/operations/capacity-metrics.md`
- `docs/finance-os/operations/security-rotation.md`
- `apps/core/tests-container/tests/finance_operations.rs` — 5 tests
- `docs/finance-os/proposals/R01/{registration,evidence,contract-impact}.md`

## Gates run

| Command | Result |
| --- | --- |
| `cd apps/core && cargo fmt --check` | clean |
| `docker info` | Docker 29.7.2 |
| `cd apps/core && CARGO_INCREMENTAL=0 cargo test` | **196 passed / 0 failed / 0 ignored** (lib unittests 126, finance_context_values 25, finance_document_math 7, finance_match_math 27, finance_properties 5, finance_receivables_shim 1, golden_parity 2, workspaces 3) |
| `cd apps/core && CARGO_INCREMENTAL=0 cargo test --manifest-path tests-container/Cargo.toml` | **523 passed / 0 failed / 0 ignored** across 55 test binaries (incl. `finance_operations` 5/5) |
| `cd apps/core && CARGO_INCREMENTAL=0 cargo clippy --all-targets -- -D warnings` | green — zero warnings |
| `cd apps/core && CARGO_INCREMENTAL=0 cargo clippy --manifest-path tests-container/Cargo.toml --all-targets -- -D warnings` | green — zero warnings |

## R01 suite: `tests/finance_operations.rs` — 5 tests, all green

`test result: ok. 5 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in ~9s`

Requirement → proof mapping (all real Postgres, no sleeps; races use
`RaceGate` barriers and `lease_ms=0` deterministic crash remnants):

- **Restore rehearsal (§18.4, §25 R01 acceptance)** —
  `restore_rehearsal_recovers_every_table_and_the_tenant_stays_usable`:
  seeds a pooled tenant (committed journal → `events` +
  `command_receipts` + `book_journals`, QUEUED `jobs` row, staged
  `outbox_events` row, catalog `users`/`tenant_assignments`), runs
  in-container `pg_dump --format=custom --no-owner --no-privileges` on
  BOTH databases (asserts `PGDMP` magic + exit 0), `docker cp`s the
  archives into a **second clean container**, `pg_restore
  --exit-on-error`, then compares every non-system base table
  row-for-row (`COUNT(*)` + ordered `md5` row digests — ~90 pool tables,
  asserted ≥ 50). Recovery acceptance: the restored tenant resolves via
  `resolve_rest`; the pre-backup `idempotency_key` replays byte-for-byte
  (`Execution::Replay`, identical `receipt.result`); a fresh key commits;
  the restored QUEUED job claims + completes on a fresh `DbRegistry`;
  the staged outbox row survives.
- **Multi-instance worker fencing (§7.2, §19.3, §25)** —
  `multi_instance_workers_never_share_a_lease_and_stale_fencing_is_rejected`:
  two independent `DbRegistry` instances (two "worker processes") race a
  12-job queue — disjoint claims, `claimed_a + claimed_b == 12`,
  `completed == 12`, `lease_lost == 0`, handler-invocation set exactly
  the 12 jobs, 12 SUCCEEDED rows. Then a single-job live lease: second
  instance claims nothing; `expire_lease` → reclaim with
  `fencing == old + 1`; stale owner's `queue::complete` and
  `queue::heartbeat` both fail `VERSION_CONFLICT / lease_lost:jobs:*`;
  live owner finalizes SUCCEEDED.
- **Crash/restart lease reclamation (§7.2)** —
  `restarted_worker_reclaims_the_dead_lease_and_runs_it_once`: a
  `lease_ms=0` crash remnant (leased by a "dead" owner, fencing n) is
  claimed and run exactly once by a different instance; the dead owner's
  heartbeat is rejected `lease_lost`.
- **No paid AI for bookkeeping (§19.4, §25)** —
  `bookkeeping_runs_with_mock_provider_and_no_paid_ai_credentials`: with
  `COPILOT_LM_PROVIDER=mock` and every `AZURE_OPENAI_*` var removed,
  `load_lm_settings` resolves `mock` + empty params, `build_lm`
  succeeds, `post_journal` commits AND replays; negative case:
  `azure_openai` without credentials fails closed naming
  `AZURE_OPENAI_ENDPOINT`.
- **Idempotent bootstrap + health semantics (§19.3)** —
  `bootstrap_rerun_is_a_noop_and_health_reports_liveness_only`: second
  `bootstrap` reports `success && !created`; `GET /health` → 200
  `{"status":"ok"}` (liveness only — readiness is finding F-01).

## Findings recorded (not fixed — code changes forbidden)

- **F-01** — no authenticated readiness endpoint; `/health` is
  liveness-only (§19.3 gap).
- **F-02** — copilot live fanout is in-process `broadcast`;
  multi-instance SSE degrades to resync; code comment names the Redis
  Streams seam.
- **F-03** — `REDIS_URL` + `chat:bridge:{tenant}`/`chat:dm:{a}:{b}`
  topic conventions declared in `realtime/hub.rs`; no Redis
  publisher/subscriber loop wired in `src/`.

## Restore-rehearsal metrics (eprinted by the test)

`R01-RESTORE tables catalog=<N> pool=<M> dump_bytes catalog=<A> pool=<B>`
— see test stdout; pool table count is asserted ≥ 50 and matches
row-for-row across every base table in both databases.
