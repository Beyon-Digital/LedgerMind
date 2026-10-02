# ADR-0007: Data-plane transactions never span entity databases

- Status: LOCKED (P01, 2026-10-02)
- Source: handoff §2 ADR-07, §14.5.

## Decision

There is no shared transaction between catalog and tenant storage, or between
two enterprise silos. Provisioning, intercompany, and consolidation use
recorded workflows, idempotent steps, explicit partial states, and durable
reconciliation. Two service calls succeeding in memory is not an atomic
two-entity transfer.

## Consequences

- Provisioning is a recorded multi-step operation
  (catalog record → schema expand → local context → mapping verify →
  membership → activation) where each step retries with the same IDs and a
  half-created entity stays inactive and repairable.
- Intercompany lifecycle is explicit:
  `PREPARED → SIDE_A_COMMITTED → SIDE_B_COMMITTED → RECONCILED` with
  pending/failed/compensation states (E05).
- Catalog authorization revocation cannot be claimed atomic with tenant
  execution — P05 defines the claim/linearization boundary
  (`contracts/v1/authorization-claims.md` intent, handoff §19.1).
