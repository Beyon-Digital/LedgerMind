# P08 evidence — outbox/inbox, leased jobs, external-effect substrate

All commands run on `devin/p08-jobs` (branched off `finance-os/integration`).
Environment: Docker (testcontainers), PostgreSQL `postgres:11-alpine`,
`CARGO_INCREMENTAL=0` for every invocation, one cargo process at a time.

## Gates run

| Command | Result |
| --- | --- |
| `cd apps/core && CARGO_INCREMENTAL=0 cargo clippy --all-targets -- -D warnings` | green — zero warnings |
| `cd apps/core && CARGO_INCREMENTAL=0 cargo clippy --manifest-path tests-container/Cargo.toml --all-targets -- -D warnings` | green — zero warnings |
| `cd apps/core && CARGO_INCREMENTAL=0 cargo test` | **156 passed / 0 failed / 0 ignored** (lib unittests 121, finance_context_values 25, finance_properties 5, golden_parity 2, workspaces 3) |
| `cd apps/core && CARGO_INCREMENTAL=0 cargo test --manifest-path tests-container/Cargo.toml` | **135 passed / 0 failed / 0 ignored** across 22 test binaries |

The jobs module is not wired into `core_lib` yet (`pub mod jobs;` is a
controller-owned edit — see `registration.md`), so the container suite compiles
it via the P05/P06 `#[path]`-include technique inside
`tests-container/tests/finance_jobs.rs`. The second clippy command above is
therefore the gate that lint-checks the new module code itself.

## P08 suite: `tests/finance_jobs.rs` — 29 tests, all green, ~12s

`test result: ok. 29 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 11.97s`

Requirement → proof mapping (all real Postgres, no sleeps; races use the
harness barriers and expired-lease probes, never wall-clock waits):

- **Outbox rows commit inside the command UoW** —
  `outbox_stages_atomically_inside_command_uow` (staged via
  `uow::execute` handler, visible after commit),
  `rolled_back_uow_leaves_no_substrate_rows` (failing UoW leaves zero
  outbox/delivery rows — the command outcome is the only commit boundary;
  the substrate never opens its own outer tx).
- **Atomic lease acquisition, no double-execution** —
  `competing_workers_claim_disjoint_jobs` (two racing `FOR UPDATE
  OF … SKIP LOCKED` claim transactions take disjoint jobs),
  `run_jobs_once_executes_exactly_once`,
  `outbox_drains_exactly_once`,
  `max_inflight_bounds_live_leases` (per-tenant live-lease cap).
- **Leases expire and reclaim; crash mid-drain** —
  `expired_lease_reclaims_and_fencing_blocks_dead_owner` (expired lease
  reclaimed by a second worker; the dead owner's fenced finalize fails
  `lease_lost` and cannot flip terminal state),
  `killed_backend_mid_finalize_reclaims_the_job` (backend terminated
  mid-finalize → row reclaimed, fencing advanced).
- **Recorded terminal states; poison → dead-letter, never infinite retry** —
  `retry_then_dead_letter_and_workitem_event` (bounded retries with
  backoff, then `DEAD` + `dead_letters` row + `substrate.dead_lettered`
  outbox event on the `workitems` channel for the P10 lane),
  `poison_dead_letters_immediately`, `unregistered_handler_dead_letters`,
  `inbox_poison_dead_letters`, `delivery_retries_then_dead_letters`,
  `dead_letters_are_durable_and_resolvable`.
- **Inbox dedupe across replays** —
  `inbox_dedupes_replays_and_rejects_digest_mismatch`
  (`UNIQUE(connector_id, external_event_id)`; digest drift conflicts,
  never overwrites),
  `inbox_process_records_receipt_and_replay_is_deduped`.
- **External-effect substrate (handoff §7.3 chain)** —
  `effect_happy_path_confirms_once`
  (`PREPARED → APPROVED → CLAIMED → SUBMITTED → CONFIRMED`),
  `restaged_effect_dedupes_on_execution_key` +
  `restage_dedupes_and_digest_drift_conflicts` (deterministic
  `execution_key` identity; replay does not re-emit),
  `idempotent_effect_reclaims_under_same_provider_key` (expired-lease
  reclaim reuses the same provider idempotency key),
  `non_idempotent_expired_lease_parks_and_reconciles` +
  `ambiguous_submit_parks_non_idempotent` +
  `ambiguous_idempotent_redrives_safely` (unestablished outcome on a
  non-idempotent dispatch parks to `OUTCOME_UNKNOWN` + dead-letter for
  reconciliation — never a fresh blind attempt; idempotent ones redrive),
  `effect_cancellation_semantics` (pre-claim cancel prevents dispatch;
  post-claim is `cancel_requested` — requested, not proven).
- **Multi-channel, bounds, isolation** —
  `multi_channel_deliveries_are_independent`,
  `claim_and_enqueue_bounds_enforced` (batch/JSON/attempts/lease caps),
  `enqueue_dedupe_and_digest_conflict`,
  `cancellation_pre_and_post_claim`,
  `silo_tenant_jobs_roundtrip` (tenant isolation via `search_path`).

## What is NOT proven here

- No real external calls: `EffectAdapter`/`OutboxAdapter` are traits with
  counting stub implementations inside the test suite; production drivers
  (webhooks, email, banks) wire later lanes.
- `WorkItem` surfacing of `dead_letters` belongs to P10 — P08 only emits the
  `substrate.dead_lettered` outbox event on the `workitems` channel.
- Registration (`pub mod jobs;`), migration ids (`tenant_template 000117`),
  and `schema_diff` baseline updates are controller-owned; exact edits are in
  `registration.md`.
