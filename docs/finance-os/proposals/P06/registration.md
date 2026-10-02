# P06 registration — shared-surface needs

Worker lane `kernel` / resource `command-kernel`. This lane touched ONLY its
allowed paths (`apps/core/src/finance/commands/*`,
`apps/core/tests-container/tests/finance_commands.rs`,
`docs/finance-os/proposals/P06/*`); the items below are the shared-surface
hooks the controller applies at integration.

## 1. Module wiring (controller-owned)

`apps/core/src/finance/mod.rs` — add one line (alphabetical, before
`context`):

```rust
pub mod commands;
```

(`pub mod finance;` in `apps/core/src/lib.rs` already exists from the
P03–P05 integrations — no lib.rs change needed.)

Until that line lands, `finance::commands` is not part of `core_lib`'s
public API. The container suite
(`tests-container/tests/finance_commands.rs`) `#[path]`-includes the
module's leaf files and declares crate-path shims
(`mod db/auth/identifiers/local/errors/ledger/finance` re-exporting
`core_lib` items), so `crate::` references inside the module resolve to the
identical concrete types the post-wiring build sees — the tested bytes are
the same.

## 2. Tenant migration (controller-owned allocation)

Proposed migration:
`docs/finance-os/proposals/P06/migrations/m2026MMDD_0000ALLOCATE_create_command_tables.{rs,sql}`
— the `.sql` is byte-identical to
`apps/core/src/finance/commands/migrations/tenant.sql` (also `include_str!`'d
by `commands::ddl::TENANT_DDL`, which is what the container suite executes).

Controller steps:

1. Allocate the next tenant_template revision id (`migrations.json`
   `next_unallocated` ≈ `000116` at branch time — verify, don't assume).
2. Rename both files to `m<date>_<id>_create_command_tables.{rs,sql}` under
   `apps/core/migrations/tenant_template/src/`; update the `include_str!`
   filename to match.
3. Register `mod m<...>;` + the `Migration` impl in
   `tenant_template/src/lib.rs` (controller-owned) and bump
   `docs/finance-os/migrations.json` head + `baseline.json` tenant head.

Creates, in the tenant schema (names unqualified — `search_path` scoped):

- enums `command_state` (`RECEIVED`,`SUCCEEDED`,`FAILED`,`DENIED`,
  `AMBIGUOUS`) and `command_outcome` (`SUCCEEDED`,`FAILED`,`DENIED`,
  `AMBIGUOUS`) — wrapped in `DO $$ … EXCEPTION WHEN duplicate_object` blocks;
- `command_receipts` — PK `command_id`, UNIQUE `(operation,
  idempotency_key)`, plus `principal_id+created_at` and partial `claim_id`
  indexes;
- `command_effects` — PK `effect_id`, FK `command_id → command_receipts`,
  UNIQUE `(command_id, ordinal)` and UNIQUE `(command_id, effect_key)`;
- `command_audit_events` — PK `audit_id`, `command_id` NULLable **without**
  an FK (denied-attempt rows are written in an independent transaction and
  deliberately do not masquerade as a receipt's history), plus entity and
  command indexes.

No catalog-side migration is proposed.

## 3. API surface — what the entrypoints call

One entrypoint per command; the handler is the domain lane's body:

```rust
uow::execute(registry, &ctx, envelope, |tx, invocation| async move {
    // domain writes on `tx` — commit/rollback with the kernel's rows
})
```

- `envelope::CommandEnvelope` — the validated command envelope
  (§6.2/§17.3): `command_type`, `contract_version`, `idempotency_key`,
  `entity_id`, `book_id`, `target`, `payload`, `source_refs`,
  `correlation_id`/`causation_id`, `approval_id`, `policy_revision`,
  `claim_id`, `posting`.
- `uow::Execution::{Committed{receipt,effects}, Replay{receipt,effects}}`
  — replay returns the stored receipt verbatim; the handler is never
  re-entered and the claim is never re-consumed.
- `uow::resolve_outcome(registry, &ctx, operation, key)` /
  `uow::resolve_by_command_id(registry, &ctx, command_id)` — §6.4 step 12
  uncertain-commit recovery from a fresh connection; `None` = nothing
  committed (no fabricated failure, no re-dispatch).
- `uow::succeeded(result, business_ids, effects)` /
  `uow::recorded(outcome, code, reason, result)` — `HandlerOutcome`
  conveniences.
- `digest::{payload_digest, command_identity, effect_identity,
  canonical_json, sha256_hex, derive_uuid}` — deterministic identities
  derivable without re-reading rows (the command id is
  `sha256("ledgermind/finance/command/v1\0" | tenant:operation:key:digest)`,
  the effect id `…/command/effect/v1 | command_id:effect_key`).
- `types::{CommandReceipt, CommandEffect, NewEffect, HandlerOutcome,
  OutcomeKind, ReceiptState, BusinessId, AuditPhase}` — the row/result
  types.
- `receipts::{read_receipt, get_receipt}`, `effects::{list_effects,
  derive_effect_ids}`, `audit::list_audit_for_command` — read surfaces for
  projections/reporting lanes.
- `ddl::TENANT_DDL` — the idempotent tenant DDL (canonical SQL).

Error surface: every failure is `error::CommandError` with a locked
vocabulary code (`error-vocabulary.md`) + reason + next-action. The
vocabulary is referenced via `finance::context::error`'s consts — no new
codes were minted.

## 4. Dependencies

No `Cargo.toml` edits anywhere. The module needs only what `core_lib`
already has: `sea-orm`, `serde_json`, `uuid`, `chrono`. SHA-256 and the
canonical-JSON digest are implemented dependency-free in
`commands/digest.rs` (verified against hashlib on the RFC vectors + padding
boundaries + UTF-8 — see `evidence.md`), which also keeps the container
suite free of a `sha2` dev-dep.

## 5. Compatibility notes

- `command_receipts.claim_id` is a bare UUID column — claims live in the
  **catalog** (`authorization_claims`), so no tenant FK is declared. The
  binding proof is `authorization_claims.accepted_command_id =
  command_receipts.command_id` (asserted by the container suite).
- `command_audit_events.command_id` is NULLable with no FK by design:
  denial-phase rows (forged scope, claim mismatch, idempotency conflict)
  have no committed receipt to reference.
- Replay reads the receipt *before* any claim acceptance — replaying a
  committed command can never be blocked by a revoked/expired claim (the
  stored outcome was authorized at execution time). This matches §6.3: the
  receipt is the system of record for "what happened".
- `state_after_digest`/`state_before_digest` on audit rows are
  handler-reported context digests — the kernel does not snapshot rows
  itself (projections own the materialized state).
