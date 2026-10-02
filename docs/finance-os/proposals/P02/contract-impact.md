# P02 contract impact

**None.**

The harness exercises and asserts existing contract behavior; it does not
change any contract surface:

- `contracts/v1/lock-order-and-transactions.md` — no edits; the staged
  driver only replicates `ledger::commit`'s existing SQL sequence inside
  test-scoped transactions for deterministic staging. It introduces no new
  lock ordering and touches no production lock path.
- `contracts/v1/error-vocabulary.md` — no edits; race/fault assertions match
  on SQLSTATE classes (`23505`, `55P03`, `40P01`) and the existing
  version-conflict `tracking_error` vocabulary.
- Event/store schema — no migrations added or altered; proofs run against
  tenant_template at head.
- Shared surfaces — no registration needs (see `registration.md`).

The only forward-looking coupling: `command_receipts`, `command_effects`,
`outbox_events`, and `outbox_deliveries` are snapshotted via
`snapshot_table_optional` (`exists: false` until the owning lanes land the
tables). When P06/P08 create them, `exists` flips to `true` — intended and
detected, not a silent drift.
