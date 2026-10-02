# ADR-0006: No global exactly-once claim

- Status: LOCKED (P01, 2026-10-02)
- Source: handoff §2 ADR-06, §7.

## Decision

Database effects inside one tenant transaction are idempotent and atomic.
Delivery and distributed workers are **at-least-once** with durable
deduplication (outbox/inbox, provider idempotency keys). External effects can
be ambiguous: represent `OUTCOME_UNKNOWN`, preserve the execution identity,
and reconcile — never claim exactly-once across unrelated systems.

## Consequences

- Retry whole safe DB transactions; NEVER retry external effects inside them.
- Unknown remote outcomes are reconciled under their original execution
  identity — not retried as a fresh transfer.
- Job claims use `FOR UPDATE SKIP LOCKED` only to claim queue rows in a short
  transaction; skipped rows are never used to compute balances/totals.
  Lease + fencing generation is required so an expired worker cannot overwrite
  a new owner's result. A DB lease alone does not fence a provider.
