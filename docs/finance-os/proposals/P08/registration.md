# P08 registration — shared-surface needs

Worker lane `runtime` / resource `jobs-kernel`. This lane touched ONLY its
allowed paths (`apps/core/src/finance/jobs/*`,
`apps/core/tests-container/tests/finance_jobs.rs`,
`docs/finance-os/proposals/P08/*`); the items below are the shared-surface
hooks the controller applies at integration.

## 1. Module wiring (controller-owned)

`apps/core/src/finance/mod.rs` — add one line (alphabetical, after
`identity`):

```rust
pub mod jobs;
```

(`pub mod finance;` in `apps/core/src/lib.rs` already exists — no lib.rs
change needed.)

Until that line lands, `finance::jobs` is not part of `core_lib`'s public
API. The container suite (`tests-container/tests/finance_jobs.rs`)
`#[path]`-includes the module's leaf files at crate root and declares
crate-path shims (`mod db/errors/finance` re-exporting `core_lib` items), so
`crate::` references inside the module resolve to the identical concrete
types the post-wiring build sees — the tested bytes are the same.

## 2. Tenant migration (controller-owned allocation)

Proposed migration:
`docs/finance-os/proposals/P08/migrations/m2026MMDD_0000ALLOCATE_create_job_substrate_tables.{rs,sql}`
— the `.sql` is byte-identical to
`apps/core/src/finance/jobs/migrations/tenant.sql` (also `include_str!`'d by
`jobs::ddl::JOBS_TENANT_DDL`, which is what the container suite executes).

Controller steps:

1. Allocate the next tenant_template revision id (`000117` is the next free
   number at branch time — verify, don't assume).
2. Rename both files to `m<date>_<id>_create_job_substrate_tables.{rs,sql}`
   under `apps/core/migrations/tenant_template/src/`; update the
   `include_str!` filename to match.
3. Register `mod m<...>;` + the `Migration` impl in
   `tenant_template/src/lib.rs` (controller-owned) and bump
   `docs/finance-os/migrations.json` head + `baseline.json` tenant head.

Creates, in the tenant schema (names unqualified — `search_path` scoped):

- enums `job_state` (`QUEUED`,`LEASED`,`SUCCEEDED`,`DEAD`,`CANCELLED`),
  `delivery_state` (`PENDING`,`CLAIMED`,`DELIVERED`,`DEAD`), `inbox_state`
  (`RECEIVED`,`PROCESSING`,`PROCESSED`,`REJECTED`,`DEAD`), `effect_state`
  (`PREPARED`,`APPROVED`,`CLAIMED`,`SUBMITTED`,`CONFIRMED`,`FAILED`,
  `OUTCOME_UNKNOWN`,`CANCELLED`) — wrapped in `DO $$ … EXCEPTION WHEN
  duplicate_object` blocks;
- `outbox_events` — PK `event_id`, UNIQUE `(entity_id, event_key)`,
  immutable payload + `payload_digest`, `available_at` gating;
- `outbox_deliveries` — PK `delivery_id`, FK `event_id → outbox_events`,
  UNIQUE `(event_id, channel)`, mutable claim/lease/retry state +
  `proof` + `dead_letter_id`;
- `inbox_messages` — PK `message_id`, UNIQUE `(connector_id,
  external_event_id)`, `payload_digest` (mismatch = conflict, never
  overwrite), `state`, `receipt`;
- `jobs` — PK `job_id`, UNIQUE `dedupe_key`, typed `handler` +
  `handler_version`, `input`/`input_digest`, `due_at`, `attempts` +
  `max_attempts`, lease triple (`lease_owner`,`lease_expiry`,`fencing`),
  `cancel_requested`, `result`, `dead_letter_id`;
- `external_effects` — PK `effect_id`, UNIQUE `execution_key` and UNIQUE
  `(connector, provider_idempotency_key)`, state chain per §7.3,
  `approved`/`approval_ref`, `provider_ref`, `evidence`, lease triple;
- `dead_letters` — PK `dead_letter_id`, UNIQUE `dedupe_key`, `source` +
  `source_id`, `reason_code`, `safe_detail`, `action_hints`,
  `resolved_at`/`resolution`.

Partial indexes `idx_*_ready (due_at)`/`idx_*_lease (lease_expiry)` where
the row is non-terminal — bounded queue scans.

`apps/core/tests-container/tests/schema_diff.rs` (controller-owned):
append these table names to the `extra_tables` expectation list —
`dead_letters`, `external_effects`, `inbox_messages`, `jobs`,
`outbox_deliveries`, `outbox_events` (sorted: `dead_letters` after
`contacts`; `external_effects` after `document_sequences`;
`inbox_messages`,`jobs` after `fiscal_years`; `outbox_deliveries`,
`outbox_events` after `media_objects`).

No catalog-side migration is proposed — all six tables are tenant-local:
outbox rows commit inside the tenant command UoW (ADR-0007 forbids
cross-database transactions), jobs deliver tenant work, and
`dead_letters`/`external_effects` are projections of tenant activity.

## 3. API surface — what the entrypoints call

Staging (inside the command UoW — callers pass the handler's `tx`):

- `outbox::stage(tx, &NewOutboxEvent)` — inserts `outbox_events` +
  one `outbox_deliveries` row per channel atomically with the business
  write; `event_id` derives from `(entity_id, event_key)` — restage
  dedupes, payload-digest drift conflicts (`outbox_payload_digest_mismatch`).
- `queue::enqueue(tx, tenant_id, &NewJob)` — dedupe on `dedupe_key`;
  input-digest drift conflicts (`job_input_digest_mismatch`).
- `effects::stage(tx, &NewExternalEffect)` — `PREPARED`, or `APPROVED`
  when `approved`+`approval_ref` are supplied; `effect_id` derives from
  `(entity_id, execution_key)`; `provider_idempotency_key` is the
  deterministic identity replay never re-emits.
- `inbox::record(tx, &NewInboxMessage)` — dedupe on
  `(connector_id, external_event_id)`; digest drift conflicts
  (`inbox_digest_mismatch`); returns `Recorded|Duplicate`.

One-shot worker passes (each claim is its own committed tx BEFORE work —
the lease survives a crash; finalize is fenced `(owner, fencing)` in a
fresh tx):

- `worker::run_jobs_once(registry, &ctx, &worker::Registry, &ClaimSpec)`
- `worker::drain_outbox_once(registry, &ctx, adapter, channel, &ClaimSpec)`
- `worker::drive_effects_once(registry, &ctx, adapter, &ClaimSpec)`
- `worker::process_inbox_once(registry, &ctx, handler, &ClaimSpec)`

Interfaces: `worker::{JobHandler, InboxHandler, OutboxAdapter,
EffectAdapter, EffectOutcome}` — production drivers wire `EffectAdapter`
per connector; the substrate performs no I/O itself.

Row-level ops (all fenced where a lease is live): `queue::{claim, get,
heartbeat, complete, fail, request_cancel}`, `outbox::{claim,
mark_delivered, mark_failed}`, `inbox::{claim, complete, fail, reject}`,
`effects::{approve, claim, mark_submitted, confirm, fail,
report_ambiguous, request_cancel, reconcile}`, `dead::{record, list_open,
resolve}`.

Types: `types::{JobRow, OutboxEventRow, DeliveryRow, InboxRow,
ExternalEffectRow, DeadLetterRow, ClaimSpec, Lease, Failure, FailureClass,
FinalizeKind, RecordOutcome, EnqueueOutcome, RunReport, JobState,
DeliveryState, InboxState, EffectState, DeadLetterSource}` + bound consts
(`MAX_CLAIM_BATCH`, `MAX_JSON_BYTES`, `MAX_ATTEMPTS_CAP`, `MAX_LEASE_MS`,
…). Errors are `error::JobsError` over the locked 17-code vocabulary —
`lease_lost:{kind}:{id}` reasons surface reclamation races as
`VERSION_CONFLICT`.

## 4. Dependencies

No `Cargo.toml` edits anywhere. Only `sea-orm`, `serde_json`, `uuid`,
`chrono` — deterministic ids derive through `commands::digest`
(`derive_uuid` namespaces `ledgermind/finance/jobs/{job,outbox,delivery,
inbox,effect,dead-letter}/v1`).

## 5. Compatibility notes

- `attempts` counts recorded handler failures only; worker crashes never
  touch it — reclaim runs on `lease_expiry` alone, so a dead worker's row
  is re-claimed without burning retry budget.
- `due_at` is the single "earliest claimable" clock (scheduled work and
  retry backoff share it); backoff is capped exponential +
  digest-derived jitter (`digest::backoff_jitter_ms` — deterministic per
  row, no RNG).
- `dead_letters` carries dedupe-stable identity `{SOURCE}:{source_id}` so
  retries never double-record; every dead-letter write also stages a
  `substrate.dead_lettered` outbox event on the `workitems` channel — the
  durable seam P10's WorkItem projection consumes (P08 deliberately does
  not build work items).
- Non-idempotent `CLAIMED`/`SUBMITTED` effects whose lease expires are
  parked `OUTCOME_UNKNOWN` with a dead-letter record — never re-driven
  blind; `effects::reconcile` (CONFIRMED/FAILED/redrive) is the only way
  out and it resolves the parked dead-letter in the same tx.
- Cancellation: pre-claim `request_cancel` is terminal (`CANCELLED`,
  never dispatchable); post-claim it only sets `cancel_requested` — the
  in-flight owner's fenced finalize stays authoritative.
