# C07 registration — shared-surface needs

Worker lane `integrations` / resource `document-delivery`. This lane
touched ONLY its allowed paths
(`apps/core/src/finance/integrations/document_delivery/*`,
`apps/core/tests-container/tests/finance_delivery.rs`,
`docs/finance-os/proposals/C07/*`); the items below are the
shared-surface hooks the controller applies at integration.

## 1. Module wiring (controller-owned)

Two lines, in two files:

`apps/core/src/finance/integrations/mod.rs` — add:

```rust
pub mod document_delivery;
```

(current file content is the doc comment only; `document_delivery` is
the first module in the directory.)

`apps/core/src/finance/mod.rs` — add (in the module block, keeping the
file's existing ordering convention):

```rust
pub mod integrations;
```

No other wiring: the module is self-contained and exports its
types/service fns through `document_delivery::mod`'s `pub use`
(`dispatch`, `requeue`, `deliver_once`, `DeliveryAdapter`,
`RecordedSink`, `DeliveryError`, all `types::*`). It declares no
registrations outside itself.

Until those two lines land, `finance::integrations::document_delivery`
is not part of `core_lib`'s public API. The container suite
`tests-container/tests/finance_delivery.rs` `#[path]`-includes each
leaf file at crate top level (identical shape to `finance_jobs.rs`) so
`super::` references resolve exactly as they do under
`finance::integrations::document_delivery`, behind crate-path shims
(`mod db`, `mod errors`, `mod finance` re-exporting `core_lib` items).
The tested bytes are identical to the post-wiring build.

**Serde-free constraint:** the module deliberately uses no `serde`
derives — JSON payloads/echoes are hand-encoded via
`serde_json::json!`; the issued snapshot is decoded through
`serde_json::{from_str,from_value}` only.

## 2. Tenant migration (controller-owned allocation)

Proposed migration:
`docs/finance-os/proposals/C07/migrations/m2026MMDD_0000ALLOCATE_create_document_delivery.{rs,sql}`
— the `.sql` is byte-identical to
`apps/core/src/finance/integrations/document_delivery/migrations/tenant.sql`
(also `include_str!`'d by `document_delivery::ddl::TENANT_DDL`, which is
what the container suite executes).

Controller steps:

1. Allocate the next tenant_template revision id (`next free: 000126`
   per dispatch — verify, don't assume). No global_catalog migration is
   needed (nothing global touched; `next free: 000005` stays free).
2. Rename both files to `m<date>_<id>_create_document_delivery.{rs,sql}`
   under `apps/core/migrations/tenant_template/src/`; update the
   `include_str!` filename to match.
3. Register `mod m<...>;` + the `Migration` impl in
   `tenant_template/src/lib.rs` (controller-owned) and bump
   `docs/finance-os/migrations.json` head + `baseline.json` tenant
   head.

Creates, in the tenant schema (names unqualified — `search_path`
scoped; VARCHAR+CHECK, no new enum types):

- `delivery_render_artifacts` — content-addressed render evidence:
  `artifact_id`, `(content_hash, template_version, render_version)`
  UNIQUE, `document_kind`, `document_number`, `source_header_id`,
  `source_snapshot_digest`, `locale`, `body_mime` (`text/html`),
  `body_sha256`, `body` (canonical HTML), `evidence_id`
  (P09 cite-able). `delivery_artifact_guard()` makes the table
  append-only: no UPDATE/DELETE.
- `delivery_intents` — one live row per
  `(header_id, channel, purpose, locale)` dedupe key, plus per-intent
  enqueue lineage (`enqueue_seq` >= 1 monotonic per requeue): pins
  `document_kind`/`document_number`/`header_id`/`snapshot_digest`,
  write-once `recipient_channel_id`/`recipient_address`,
  write-once `artifact_id`, `status`
  (`QUEUED`/`DELIVERED`/`DEAD`/`CANCELLED`), `attempt_count`,
  `last_error_*`, write-once `dead_letter_id`, write-once
  `delivered_at`/`delivery_receipt`, `command_id`, `row_version`.
  `delivery_intent_guard()` enforces in DDL: identity columns frozen;
  recipient/artifact write-once; `row_version` must advance by 1;
  transitions `QUEUED`→{`QUEUED`,`DELIVERED`,`DEAD`,`CANCELLED`} at the
  same `enqueue_seq`, `DEAD`→`QUEUED` only with a strictly larger
  `enqueue_seq` (requeue), `DELIVERED`/`CANCELLED` terminal;
  `delivered_at`/`delivery_receipt` may be written exactly once, only
  into `DELIVERED`.
- `delivery_attempts` — append-only per-attempt evidence:
  `attempt_id` (digest-derived), `intent_id`, `job_id`, `attempt_no`,
  `artifact_id`, `recipient_address`, `provider_message_key`
  (deterministic per intent — the adapter-level exactly-once dedupe
  key), `outcome` (`SENT`/`FAILED_RETRYABLE`/`FAILED_PERMANENT`),
  `failure_code`/`failure_reason`, `provider_ref`, `deduplicated`.
  `delivery_attempt_guard()` makes the table append-only.

## 3. Jobs/outbox substrate notes (normative)

- Delivery runs on P08 `jobs`: `document_delivery.deliver` is the
  handler identity embedded in `input.handler` (version 1); the input
  pins `intent_id` + `enqueue_seq` + `provider_message_key`.
- `deliver_once` mirrors `drain_outbox_once`'s transaction discipline:
  claim tx → per-job prepare tx (read intent/artifact, stamp the send
  envelope) → send OUTSIDE any transaction → fenced finalize tx
  (`queue::complete`/`queue::fail` on lease+fencing; lease-lost is
  tallied, never fatal).
- Receipts go through `outbox::stage` in the finalize tx
  (`event_type` `document_delivery.delivery_receipt`, deterministic
  `receipt:<intent_id>` event key — re-finalization of the same intent
  replays the same event key rather than inserting a second row).
- Provider sends are idempotent by `provider_message_key =
  digest(intent_id)` — a crashed-and-reclaimed job re-sends the same
  key and the adapter reports `deduplicated = true`; the receipt and
  intent stamp still land exactly once.
- Failure classification rides `queue::fail`: `FailureClass::Retryable`
  → substrate backoff (`due_at` delay, attempts recorded);
  `Permanent`/attempts-exhausted → `DEAD` + `dead_letters` +
  `substrate.dead_lettered` outbox → `workflow::sync_dead_letter_work_items`
  projects the WorkItem. `service::requeue` gives a DEAD intent a fresh
  job at `enqueue_seq+1`.
- No `MAX(number)+1`, no sequences; attempts never mutate financial
  state (§25: a failed delivery leaves the issued document and its
  journal untouched — proven by `delivery_failure_does_not_reverse_invoice`).

## 4. API surface registration (note for the perimeter lane)

Command operations this package exposes (capability in brackets):

- `document_delivery.dispatch` — `invoice:issue` | `bill:post` by
  document kind (outer gate), plus a second ISSUED-check + capability
  pin inside the handler.
- `document_delivery.requeue` — same capability set.
- Job handler registration: `document_delivery.deliver` (version 1) —
  the perimeter/worker host calls `worker::deliver_once` with a
  `DeliveryAdapter` impl; the lane ships `RecordedSink` (fake — no real
  SMTP, §25).

See `contract-impact.md` for the naming/capability decisions that need
contract-level ratification.
