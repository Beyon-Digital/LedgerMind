# C07 contract-impact — decisions needing contract-level ratification

Items where this package chose a convention the v1 contracts did not
spell out. Each is implemented; each needs the controller's stamp (or a
counter-proposal) before the API surface is locked.

## 1. Command-type vocabulary

- `document_delivery.dispatch` — dispatch one delivery intent for an
  issued document (issue-side: INVOICE-family today; the channel
  carries `purpose` for invoice-vs-statement later).
- `document_delivery.requeue` — create a fresh leased job for a DEAD
  intent at `enqueue_seq + 1` (operator recovery path after a
  dead-letter is triaged).
- `document_delivery.deliver` — the leased-job handler identity
  (version 1) embedded in job `input.handler`; `worker::deliver_once`
  refuses mismatched handlers with a permanent failure.

## 2. Capability mapping

`roles.rs` has no dedicated delivery capability; this lane maps
dispatch/requeue onto the issuing capability of the document's side —
`invoice:issue` for receivable kinds, `bill:post` for payable kinds —
on the argument that releasing a rendered artifact to a party channel
is part of the issue authority's trust domain. The perimeter gate runs
outside the UoW (same shape as C02's issue) and the handler re-pins the
capability inside the transaction. If the program wants a
`delivery:send` capability added to `roles.rs`, that is a
controller-owned registry edit — the module reads capabilities only
through `capability::*` constants.

## 3. Outbox event vocabulary

- `document_delivery.delivered` (contract_version 1) — the delivered
  receipt: `intent_id`, `header_id`, `document_number`,
  `provider_message_key`, `provider_ref`, `deduplicated`,
  `artifact_id`, `content_hash`. Event key
  `delivery-receipt:<intent_id>` — deterministic, so exactly-once is
  enforced by the `UNIQUE(entity_id, event_key)` constraint even if
  staging replays.
- Dead-letter notification rides the substrate's existing
  `substrate.dead_lettered` event on the `workitems` channel — no new
  event type; `workflow::sync_dead_letter_work_items` projects the
  WorkItem unchanged.
- Artifact publication is NOT an outbox event — the artifact row itself
  is evidence-citeable (`evidence_id`, `artifact_object_key`).

## 4. Adapter boundary (no real SMTP — §25)

`DeliveryAdapter` is the send boundary: `send(&OutboundMessage) ->
SendReceipt`. The lane ships `RecordedSink` — an in-process fake that
records `RecordedSend`s and can be armed with classified failures
(`fail_next`/`fail_always`) — and CI never performs a real send. A
real sender (SMTP, SES, SendGrid) is a later package implementing the
same trait; `provider_message_key = ledgermind-delivery:<intent_id>`
is the provider-side idempotency key the contract already assumes.

## 5. Render contract

- `render_document(snapshot, locale)` is PURE: identical snapshot +
  template_version + render_version + locale ⇒ byte-identical
  `body` (canonical HTML, `body_mime = "text/html"` — PDF-ready input;
  no binary PDF artifact in v1 — §7.5 calls for a "PDF-ready
  representation", HTML is the delivery-ready canonical form).
- `content_hash = sha256(body)` is the artifact address;
  `(content_hash, template_version, render_version)` is UNIQUE so
  re-rendering the same frozen snapshot reuses the artifact row —
  deterministic + content-addressed (evidence).
- The render reads ONLY the issued snapshot JSON — never the mutable
  draft state — and never mutates financial state inside the delivery
  pipeline (no journal writes, no document writes; the
  no-reversal proof asserts the journal stays empty).
- Retry semantics: `enqueue_seq` lineage means a retried or requeued
  delivery reuses the same frozen `document_number`/snapshot — the
  acceptance rule "retry reuses same document number/version" is
  structural, not a re-render.

## 6. Error vocabulary usage

Only the locked 17-code set is emitted: `FORBIDDEN`
(capability/lifecycle/recipient), `RESOURCE_NOT_FOUND` (header,
intent), `IDEMPOTENCY_CONFLICT` (same dedupe key, different material),
`VERSION_CONFLICT` (fenced writes), `FEATURE_UNAVAILABLE` (channel
outside v1 set), `RETRYABLE_CONFLICT` (contention),
`DEPENDENCY_UNAVAILABLE` (storage). Missing or invalid recipients are
`FORBIDDEN` with reason tokens `recipient_missing` /
`recipient_invalid` / `channel_scope` — typed failures, never a
silent skip.

## 7. Intent lifecycle vs the guard vocabulary

`delivery_intents` carries a small status machine the DDL itself
enforces (`delivery_intent_guard`): `QUEUED`→
{`QUEUED`(retry attempt, same seq), `DELIVERED`, `DEAD`, `CANCELLED`};
`DEAD`→`QUEUED` only with strictly larger `enqueue_seq` (the requeue
path); `DELIVERED`/`CANCELLED` terminal (idempotent restamp only).
Recipient/artifact/document identity are write-once. This keeps the
exactly-once story provable in DDL even if a handler regresses.
