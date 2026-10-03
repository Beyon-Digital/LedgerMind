# C07 evidence — issued-document render + reliable email delivery

Worker lane `integrations` / resource `document-delivery` / branch
`devin/c07-document-delivery` off `finance-os/integration`.

## Gates run (from `apps/core`, `CARGO_INCREMENTAL=0`, one cargo process at a time)

| Command | Result |
|---|---|
| `cargo test` (default suite) | **195 passed / 0 failed / 0 ignored** |
| `docker info --format '{{.ServerVersion}}'` | `29.7.2` — daemon running (ephemeral testcontainers spawn per case) |
| `env -u SKIP_DOCKER_TESTS cargo test --manifest-path tests-container/Cargo.toml` | **263 passed / 0 failed / 0 ignored** across 31 binaries — every prior suite plus **11 `finance_delivery`** |
| `cargo clippy --all-targets -- -D warnings` | clean |
| `cargo clippy --manifest-path tests-container/Cargo.toml --all-targets -- -D warnings` | clean |
| `cargo fmt` | applied; `git status` shows only files inside allowed paths |

`SKIP_DOCKER_TESTS` was fully UNSET (`env -u` — the suite treats an
empty-but-set var as "skip"). Docker daemon running (postgres image
already present); no suite skipped — all 11 `finance_delivery` cases
ran against real Postgres.

## What the container suite proves (`tests-container/tests/finance_delivery.rs`)

11 `#[tokio::test]` cases on real Postgres via the P02 harness (pool
tenant per case, deterministic `lease_ms=0` crash probes and `due_at`
time-travel — no sleeps). The module is consumed the same way as prior
unwired lanes: `#[path]`-include of every leaf file at crate top level
+ `db`/`errors`/`finance` shims — identical bytes to the post-wiring
build.

- **`render_is_deterministic_and_content_addressed`** — rendering the
  same issued snapshot twice yields byte-identical bodies; the
  `content_hash` (sha256) addresses the artifact; a second render of
  the same document reuses the artifact row (`UNIQUE(content_hash,
  template_version, render_version)`); HTML carries the frozen facts
  (number, dates, totals, line rows) verbatim.
- **`dispatch_pins_intent_artifact_and_job`** — one dispatch commits
  intent + artifact + leased job atomically: the intent pins
  `document_kind`/`document_number`/`header_id`/`snapshot_digest`, the
  write-once recipient (C01 channel id + address) and `artifact_id`;
  the job is `document_delivery.deliver` v1 carrying `intent_id`,
  `enqueue_seq`, `provider_message_key`; the receipt lists every
  written row.
- **`dispatch_replay_and_param_dedupe`** — same idempotency key →
  `Replay` with no second intent/job; different key, same identity →
  `IDEMPOTENCY_CONFLICT`-family denial, nothing written twice.
- **`deliver_once_sends_records_and_receipts`** — the worker claims,
  sends exactly once on the deterministic `provider_message_key`,
  records `SENT` attempt #1, stamps the intent `DELIVERED` with
  `delivered_at` + receipt JSON once, and stages the
  `document_delivery.delivered` outbox receipt — job ends `SUCCEEDED`.
- **`crash_mid_delivery_recovers_without_double_send`** — a job claimed
  under a `0ms` lease (the crashed worker) is reclaimed; the sink has
  already recorded a send under the same `provider_message_key`; the
  recovered pass completes with `deduplicated = true`, exactly one
  recorded send, one attempt row, one receipt — no double-send, no
  lost intent.
- **`retryable_failure_recovers_with_same_document_number`** — a
  transient send failure dead-letter-free retries via substrate
  backoff (`due_at` time-travel makes it due); the retry reuses the
  SAME `document_number`/snapshot/artifact; the success lands
  `attempt_count = 2`, one `FAILED_RETRYABLE` + one `SENT` attempt.
- **`permanent_failure_dead_letters_to_workitem_then_requeue`** — a
  permanent failure dead-letters the job (`dead_letters` +
  `substrate.dead_lettered` outbox + `workitems` channel delivery),
  flips the intent `DEAD` with `dead_letter_id` + `last_error_*`;
  `workflow::sync_dead_letter_work_items` projects exactly one
  WorkItem; `service::requeue` gives the dead intent a fresh job at
  `enqueue_seq+1` which delivers on the next pass.
- **`recipient_failures_are_typed_and_atomic`** — party with no
  EMAIL channel → `FORBIDDEN`/`recipient_missing`; a second broken
  shape → the typed channel/recipient failure; nothing written (no
  intent, no artifact, no job).
- **`dispatch_guards_hold`** — dispatch on a DRAFT header →
  `document_not_issued`; unknown header → `RESOURCE_NOT_FOUND`; a
  `DATA_ENTRY` member lacking `INVOICE_ISSUE` → `FORBIDDEN` at the
  perimeter gate; replayed-with-different-material → conflict.
- **`tenant_ddl_guards_hold`** — the DDL guard triggers themselves:
  artifact UPDATE/DELETE → `append_only_violation`; frozen
  `document_number` edit → `frozen_column_violation`;
  `recipient_address` write-twice → `recipient_mutation_violation`;
  `DELIVERED`→`QUEUED` → `status_transition_violation`; non-advancing
  `row_version` → `row_version_violation`; attempt row UPDATE/DELETE
  → `append_only_violation`.
- **`delivery_failure_does_not_reverse_invoice`** — after a
  dead-lettered delivery the issued invoice still stands: header
  `ISSUED`, journal rows unchanged, intent `DEAD` — no reversal
  (§25).

## Handoff §25 acceptance mapping

- *Deterministic versioned PDF artifact from issued snapshot* →
  `delivery_render_artifacts` + `render_document`; canonical HTML is
  the delivery-ready representation (§7.5's "PDF-ready"), pinned by
  `template_version`/`render_version`/`content_hash`.
- *Queued delivery/attempt evidence and retry state* →
  `delivery_intents` + `delivery_attempts` + P08 `jobs` retry/dead
  state.
- *Fake adapter and delivery WorkItems* → `RecordedSink` +
  `substrate.dead_lettered` → `work_items` projection.
- *Retry reuses same document number/version* → `enqueue_seq` lineage;
  the intent/artifact are write-once and the retry re-reads them.
- *Delivery failure does not reverse invoice* → proven test; no
  journal/document mutation anywhere in the pipeline.
- *No real customer email in CI* → `RecordedSink` only;
  `DeliveryAdapter` is the trait a real sender implements later.
- *No network call inside invoice transaction* → the send runs
  OUTSIDE any transaction between the prepare and finalize txs.
