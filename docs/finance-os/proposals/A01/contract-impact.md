# A01 contract impact

Normative basis: `docs/finance-os/handoff.md` §16 (copilot integration),
`contracts/v1/{command-envelope,approval-binding,error-vocabulary}.md`.
This lane is contract-*adjacent*: it consumes the frozen v1 surfaces and
adds one lane-internal contract version for the bridge result shape. No v1
contract text changes are requested.

## Consumes (unchanged v1 contracts)

- **`command-envelope.md`** — `execute` builds a real `journal.post`
  `CommandEnvelope` (`contract_version`, `idempotency_key`, `principal`,
  `posting` scope, `approval_id`, `source_refs`) and hands it to
  `uow::execute`. The bridge never writes outside the receipt path.
- **`approval-binding.md`** — the envelope's `approval_id` is covered by
  `payload_digest` over `PayloadView{approval_id: None}` (the bound
  material); `verify_binding` + `consume_binding` enforce scope, digest,
  freshness, single-use; the APPROVAL evidence object links back via the
  APPROVED_BY provenance edge.
- **`error-vocabulary.md`** — `GroundingError` carries exactly the locked
  17-code set (`code()` + `reason()`), preserving kernel codes verbatim:
  `FORBIDDEN` (unbounded query, missing scope, injection-denied tool),
  `APPROVAL_REQUIRED`/`APPROVAL_STALE` (binding verification),
  `RESOURCE_NOT_FOUND` (journal/entity misses), `RETRYABLE_CONFLICT`
  (storage), `INVALID_CURRENCY`/`RATE_REQUIRED`/`UNBALANCED_POSTING`
  (plan::decode — identical to direct `journal.post` errors so intent and
  execution refuse identically).

## Adds (lane-internal — `BRIDGE_CONTRACT_VERSION = 1`)

- **`BridgedOutcome`** — the bridge's verdict enum mapping P06 receipt
  state onto `EffectOutcome` semantics: `Committed`/`Replay` → Succeeded,
  `Denied` → Denied, `Failed` → Failed, `CommittedUnverified`/`Unknown` →
  Ambiguous. `CommittedUnverified` surfaces `pending_note() =
  "committed; verification pending"` — pending, never a retryable failure
  (§16.3). `Ambiguous` receipts map to `CommittedUnverified` pending
  verification (the AMBIGUOUS producer is the recovery lanes' hook).
- **`AuthzDecision`** — `DirectRead` | `RequiresApproval{operation}` |
  `Denied` | `Unbridged`; derived ONLY from the tool registry contract
  (scope + effect class) and the caller's scopes. Document content is
  never an input (injection wall, §16 acceptance).
- **`GroundedAnswer`** — bounded page (`limit` required, ≤100), keyset
  `next_cursor`/`has_more`, `snapshot_at` freshness, per-fact
  `citation`/`date`/`currency`/`source`/`authoritative`. Memory facts are
  always `authoritative: false` — a conversation summary can never
  override journal truth.
- **`agent.memory.record`** — new command operation for durable memory
  provenance (evidence object `AGENT_MEMORY` + DERIVED_FROM/SUPERSEDES
  edges). Goes through `uow::execute` with a minted claim like every other
  bridged operation.

## Compatibility notes

- `submit_journal_entry` tool args (`debit_amount`/`credit_amount`) are
  translated to the `journal.post` payload shape (`debit`/`credit`) at
  intent time and validated by the same `plan::decode` the posting handler
  runs — a bridged call can never post an entry a direct call couldn't.
- `bridged_post` receipts carry `approval_id` linkage via payload-digest
  coverage + `approvals.consumed_command_id` + the APPROVED_BY edge —
  no schema change to `command_receipts`.
- Replay returns the original receipt (`deduplicated`/`Replay` outcome) —
  retried tool invocations never double-post.
