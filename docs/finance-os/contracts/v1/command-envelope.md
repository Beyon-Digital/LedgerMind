# Contract: command envelope, receipts, and effect identities (v1)

Locked in P01. Normative source: handoff §6.2–6.4. Implemented by P06.

## Envelope fields

- Server-assigned `command_id`; caller-supplied stable `idempotency_key`.
- `command_type` + `contract_version`.
- Explicit entity/book references validated against the resolved execution
  context.
- Target resource + expected version (or expected-version set for composites).
- Canonical typed payload + deterministic digest (canonicalization normalizes
  typed fields, object order, dates, exact decimals, defaults, Unicode policy
  — hash business meaning, not request formatting).
- Source document/event references; correlation/causation IDs.
- Optional bound `approval_id` + policy revision.
- Never: model-supplied execution scope, schema name, DSN, asserted roles.

## Receipts

`command_receipts`: unique per tenant+operation+idempotency-key; state,
result/error, business IDs, effect IDs. Cross-actor retries need authorized
access to the original command — never leak its result.

`command_effects`: unique per command+ordinal; deterministic effect IDs
derived from stable command identity + explicit effect key (reviewed
UUIDv5/hash) — never fresh randomness on retry. One command may project
several book effects via one versioned posting-batch event; if several ledger
events are used each gets its own stable effect ID (existing
`ai_executions`/event metadata `execution_id` uniqueness must not be
violated).

## Truthful outcomes

`Succeeded | Failed | Denied | Ambiguous` are distinct everywhere — dispatch,
tool invocation, HTTP success, provider acceptance, and committed financial
success are different facts (FIN-011).
