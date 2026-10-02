# ADR-0008: New REST surface; old clients preserved

- Status: LOCKED (P01, 2026-10-02)
- Source: handoff §2 ADR-08, §17.

## Decision

New entity/book-aware domain APIs live under `/api/v2/finance/*`. Existing
`/api/v1/*`, `/graphql`, local endpoints, and realtime shapes keep working
through compatibility adapters. Shared transport stays in
`packages/api-client` — no new client cache implementation, no Relay.

## Consequences

- v2 route groups: `/organizations`, `/entities`, `/books`, `/periods`,
  `/dimensions`, `/commands/{id}`, `/action-previews`, `/work-items`,
  `/approvals`, `/parties`, `/items`, `/invoices`, `/bills`, `/credits`,
  `/payments`, `/allocations`, `/bank-accounts`, `/statement-imports`,
  `/reconciliations`, `/reports`, `/home-summary`, `/money-position`,
  `/evidence`, `/capabilities` (handoff §17.1).
- No generic `PATCH status=PAID`; state transitions are typed commands.
- Typed Rust models are the contract source; generated/mechanically-verified
  TypeScript in `packages/api-client` — no hand-maintained divergent DTOs
  (`contracts/v1/api-surface.md`).
- Money-affecting commands require an idempotency key; versioned edits require
  `expected_version`/`If-Match`; previews carry source versions, expiry, and a
  digest; stale previews are rejected.
