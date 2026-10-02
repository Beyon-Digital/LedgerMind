# ADR-0001: Retain a modular monolith and explicit workers

- Status: LOCKED (P01, 2026-10-02)
- Supersedes: none. Source: handoff §2 ADR-01.

## Decision

Keep `apps/core` as the single service. Add bounded domain modules under
`apps/core/src/finance/` and a worker entrypoint that reuses the same domain
services. No microservices, no second ledger, no second auth system, no queue
platform built to distribute work between agents. API and worker process
separation is allowed; business semantics stay shared.

## Consequences

- All domain logic compiles into the same crate and is callable
  transaction-internally (see ADR-0006/0007 for what may NOT be in a tx).
- Module ownership follows handoff §21 (`finance/identity`, `context`,
  `authorization`, `commands`, `posting`, `jobs`, `evidence`, `workflow`,
  `commercial`, `receivables`, `payables`, `settlements`, `banking`,
  `reconciliation`, `integrations`, …). A module must not own what the table
  assigns elsewhere.
