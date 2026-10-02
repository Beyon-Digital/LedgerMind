# P06 contract impact

Lane `kernel` / `command-kernel`. The prompt referenced
`contracts/v1/{idempotency-receipt,audit-event,effect-identity}.md` — those
files do not exist; the semantics they would have carried live in
`contracts/v1/command-envelope.md` + handoff §6.3/§6.4. This note records
every place the implementation fixed a semantic choice the normative text
left open (or where the lane's interpretation should be ratified), so the
controller can adjudicate at integration.

## Interpretations that became concrete

1. **Replay short-circuits before claim acceptance.** §6.4 lists "receipt
   claim/read" between the auth fence and claim consumption. The kernel
   reads the receipt *unlocked* first and returns terminal outcomes
   verbatim — replay never re-executes and never consumes a fresh claim.
   Rationale: the stored outcome was authorized at execution time; a
   revoked or expired claim must not be able to block recovery of a
   committed result. The claims contract (`one accepted command consumes a
   claim`) is preserved: exactly one fresh command is authorized per claim.

2. **Denied commands persist an independent audit row.** §6.3/§6.4 require
   rejected commands to leave an audit fact, but a rejected command's UoW
   rolls back by definition. The kernel writes the denial-phase audit row
   in a *follow-up* tenant transaction (`command_audit_events.command_id`
   NULLable, no FK — these rows are not part of any receipt's history).
   Denial class: `FORBIDDEN`, `IDEMPOTENCY_CONFLICT`, `WRITE_IN_PROGRESS`,
   `RETRYABLE_CONFLICT`. Write failure is best-effort (swallowed) — a
   denial never masks itself as another error.

3. **`AMBIGUOUS` in both enums.** The vocabulary's `OUTCOME_UNKNOWN` needs a
   persisted state value for "commit uncertain, recovery in progress"
   receipts. `command_state`/`command_outcome` include `AMBIGUOUS`; the
   kernel never writes it today (a RECEIVED row cannot survive commit — the
   insert and finalize share one transaction) but recovery paths in later
   lanes can record it.

4. **Effect identity scheme** — `contracts/v1/command-envelope.md` says
   effects are "named, deterministic." Fixed as
   `sha256("ledgermind/finance/command/effect/v1\0" | command_id:effect_key)`
   → UUID. `effect_key` is handler-chosen (e.g. `"ledger-event:0"`),
   deduped by UNIQUE `(command_id, effect_key)`; `request_digest` defaults
   to the command's payload digest so replays reproduce ids without reads.

5. **Command identity** — `sha256("ledgermind/finance/command/v1\0" |
   tenant_id:operation:idempotency_key:payload_digest)` → UUID. All four
   components are required: tenant scoping is part of identity, and the
   digest binds identity to content (same key + different payload ⇒
   different identity ⇒ the UNIQUE key on `(operation, idempotency_key)`
   catches it as `IDEMPOTENCY_CONFLICT`).

6. **Cross-principal replay** — same key, different principal id ⇒
   `FORBIDDEN` (`cross_actor_receipt`). The recorded outcome never leaks
   to a different actor even inside the same entity.

7. **Receipt uniqueness** — `(operation, idempotency_key)` per tenant
   schema, not `command_id` alone: `command_id` is deterministic from the
   same inputs, so the pair is the natural linearization point.

## Vocabulary — no new codes

All error paths use codes from `contracts/v1/error-vocabulary.md` exactly
(the module imports `finance::context::error`'s consts). Mapping table in
`commands/error.rs`:

- `PersistenceError::TenantResolution` → `RESOURCE_NOT_FOUND`
- `PersistenceError::{Config,SiloRouting,Storage}` → `DEPENDENCY_UNAVAILABLE`
- `AuthorizationError`/`ContextError` → `e.code()` (already vocabulary)
- `DbErr` → `DEPENDENCY_UNAVAILABLE` (`storage` reason carries detail)

## Open question for the controller

`command_audit_events.command_id` is NULLable without an FK (point 2). If
the audit contract wants a hard FK, denied-attempt rows would need a
synthetic receipt row instead — this lane chose the NULLable column as the
lower-integrity-cost option; flag in review if the other reading is meant.
