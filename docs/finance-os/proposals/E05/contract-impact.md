# E05 — Contract impact

## Capability mapping (§8.1 fixed vocabulary)

| Command | v1 capability |
|---|---|
| `intercompany.operation.prepare` | `journal:post` |
| `intercompany.operation.commit` | `journal:post` |
| `intercompany.counterpart.accept` / `intercompany.counterpart.reject` | `journal:post` |
| `intercompany.operation.compensation_required` / `intercompany.operation.compensate` | `journal:adjust` |
| `intercompany.operation.reconcile` | `payment:reconcile` |
| reads (`get_operation`, `list_operations`) | `party:read` |

All tokens already exist in `authorization::roles::capability` (P05
vocabulary) — **no new capability names, no scope names, no seed rows**.

No-impersonation is structural, not a new capability: the counterpart
side's commands run under the RECEIVER's `ResolvedExecutionContext` on
the receiver's database (the inbox handler is constructed per-plane);
the sender context only ever stages outbox events. Counterpart
acceptance additionally requires a P10 approval bound to the operation
(`approval::request` + `verify_binding` +
`consume_binding`), and the recovery path enforces SoD — the principal
that prepared the operation can never mark or post its own
compensation.

## Command surface

Seven new `command_type` strings under the `intercompany.*` prefix
(`finance::intercompany::types::command`); `contract_version` =
`CONTRACT_V1 = 1`, matching the established v1 envelope contract — no
envelope shape change, no new idempotency semantics (same
`uow::execute` keyed-command pipeline; replays converge with zero new
effects).

## Cross-database event surface (new)

Five versioned event payloads staged on outbox `channel =
"intercompany"` and consumed by `IcInbox` on the counterpart plane:

| `payload.event` | direction | effect on the receiving row |
|---|---|---|
| `ic.intent.v1` | A → B | stages the side-B row `PENDING_ACCEPTANCE` + approval request + `IC_COUNTERPART_PENDING` work item |
| `ic.committed.v1` | B → A | `SIDE_A_COMMITTED → SIDE_B_COMMITTED` + `IC_RECONCILE_DUE` item |
| `ic.rejected.v1` | B → A | `SIDE_A_COMMITTED → COMPENSATION_REQUIRED` + required `IC_COMPENSATION_REQUIRED` item |
| `ic.reconciled.v1` | A → B | `SIDE_B_COMMITTED → RECONCILED` + resolves open items |
| `ic.compensated.v1` | A → B | `PENDING_ACCEPTANCE → COMPENSATED` + resolves the approver item |

Every payload carries `origin` (the saga origin = recorded_side 'A'
row's entity/tenant) and `counterpart` (the receiving side's
entity/tenant on whichever plane staged it) — the transport routes
strictly on `payload.counterpart.tenant_id`. `ic.intent.v1` embeds the
full `PrepareSpec` + `intent_digest`; the receiver re-hashes the
material (`check_intent_material`) before staging its row — a tampered
intent is a permanent Failure (dead-lettered by P08), never a guessed
row.

Contradictory late arrivals (committed-after-rejected,
compensated-after-committed, committed-on-terminal) never overwrite
committed facts: they file an `IC_CONFLICT` work item for a human and
leave the row untouched — a permanent Failure would just dead-letter
and hide the divergence.

## Error vocabulary

No new codes — the lane reuses the fixed §vocabulary: `FORBIDDEN`,
`NOT_FOUND`, `CONFLICT`, `DUPLICATE_CONFLICT`, `IDEMPOTENCY_CONFLICT`,
`APPROVAL_REQUIRED`, `APPROVAL_STALE`, `APPROVAL_DENIED`,
`PAYLOAD_INVALID`, `STATE_CONFLICT`, `RATE_REQUIRED` (surfaced through
`fx::error::FxError` From-impl when a pinned `rate_version_id` is
absent), `FEATURE_UNAVAILABLE`, `RETRYABLE_CONFLICT`. `IcError` carries
`{code, reason, next_action}` and converts to `CommandError` via
`into_command()`.

## Money + journal contract

- Money stays Monetary_String over `NUMERIC(28,4)`, rendered only via
  `render::format_money`; journal lines are ALWAYS the book's
  functional currency — cross-currency conversion happens in the domain
  handler through `fx::rates::require_bound` + `Money::convert` BEFORE
  `commit_journal`, with provenance recorded at
  `detail->'committed'->'conversion'` (`rate_version_id`, `rate_id`,
  direction, residuals).
- One journal per side per lifetime: `commit_journal` keys
  `"{command_key}#{side-a|side-b|compensation}"` — replayed commands
  converge on the same journal id; due-to/due-from can never double.
- `ic_operations.committed_journal_id` and `compensation_journal_id`
  are write-once (trigger-enforced); the committed side is never
  deleted or updated — compensation is a NEW journal on the same row.
- Lock ordering follows the P07 posting contract: `for_update` on the
  saga row precedes `commit_journal` inside the same tenant tx; the
  outbox stage is last, in-transaction.
