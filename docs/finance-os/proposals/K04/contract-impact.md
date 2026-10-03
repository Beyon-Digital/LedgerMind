# K04 — contract-impact.md

Surface changes to the Finance OS v1 contracts. Everything below is
additive inside the lane's allowed paths; no existing contract file
needed editing (no edits were made — this note is the record the
controller folds into the shared vocabulary if it wants them canonical).

## New operations (`psp.*`)

`psp.connection.open`, `psp.connection.request_activation`,
`psp.connection.activate`, `psp.dispatch.submit`,
`psp.dispatch.reconcile`, `psp.dispatch.attest`, `psp.webhook.receive`,
`psp.settlement.pull`, `psp.settlement.land` — all `contract_version: 1`,
all through `uow::execute` (typed receipts, dedupe-by-idempotency-key,
effect journaling).

## New denial / error vocabulary (`psp.*`)

Denials are recorded receipts (DENIED + FORBIDDEN + reason) wherever a
WorkItem or evidence row must commit with the refusal; hard errors carry
`code`/`next_action` in the P05 taxonomy.

- `psp.activation_required` — dispatch attempted on a LIVE connection
  not yet activation-approved (DENIED + `psp.connection.activation_required`
  WorkItem).
- `psp.reconcile_required` — re-dispatch attempted while the dispatch is
  parked OUTCOME_UNKNOWN (DENIED; never blind re-submit).
- `psp.already_terminal` / `psp.dispatch_not_terminal_transition` —
  terminal-state / retrograde violations.
- `psp.connector_not_idempotent` — redrive on a connector that declared
  `idempotent_submit=false`.
- `psp.dispatch_not_parked` — `reconcile`/`attest` on a dispatch that
  isn't parked (DENIED).
- `psp.effect_in_flight` — redrive while the external effect is
  CLAIMED/SUBMITTED.
- `psp.connection_mismatch` / `psp.provider_mismatch` /
  `psp.connector_mode_mismatch` / `psp.intent_not_approved` /
  `psp.intent_mismatch` / `psp.amount_currency_mismatch` — material /
  identity violations.
- `psp.report_conflict` / `psp.line_conflict` — settlement redelivery
  with mutated content (CONFLICT status + WorkItem, never overwrite).

## New parked surfaces

- `psp.connection.activation_required` (queue `payables`)
- `psp.webhook.unregistered` / `psp.webhook.unverifiable` /
  `psp.webhook.unprocessable` / `psp.webhook.unknown_dispatch` /
  `psp.event.material_mismatch` (queue `banking`)
- `psp.dispatch.outcome_unknown` / `psp.dispatch.failed` /
  `psp.dispatch.refunded` / `psp.dispatch.chargeback` /
  `psp.dispatch.provider_not_found` (queue `payables`)
- `psp.settlement.report_conflict` / `psp.settlement.line_conflict`
  (queue `banking`)

All dedupe-keyed (`work_item_key` digests) so re-arrival of the same
fact re-uses the parked item rather than spamming new ones.

## New derived identities (digest.rs)

- `connection_id`, `dispatch_id`, `provider_event_row_id`,
  `report_row_id`, `line_row_id` — sha256 version-5-style namespaced
  UUIDs (deterministic, content-derived).
- `connection_digest` / dispatch material snapshots — approval binding
  material (the activation approval binds over the live connection row
  revision; the dispatch re-verifies the *intent's* bound digest exactly
  as the C05 release path does before consuming it).
- Webhook verifier `sha256-ts-v1`: `hex(sha256("{secret}.{ts}.{raw}"))`
  + `|now−ts| ≤ replay_window_secs` (default 300s) over the RAW body
  before parsing, constant-time compare. Descriptor-declared — a real
  adapter declares its own verifier name.

## Consumed existing contracts (unchanged)

- `payment_source_events` dedupe is the money-side settlement claim —
  unchanged, just exercised via `provider_source` on `RecordSpec`.
- `IntentConnector::{Sandbox,Live}` unchanged; dispatch enforces
  connector-mode equality.
- K01 `bank_imports`/`bank_import_rows`/`bank_statement_lines` contract
  unchanged — the land path feeds the canonical CSV through
  `imports::stage/parse` + `commit::commit`, no new banking contract.
- `external_effects` / `inbox_messages` / `dead_letters` schemas
  unchanged — K04 is a consumer.
- `payment:release` / `payment:reconcile` / `bank:import` capability
  strings reused; no new capability names.
