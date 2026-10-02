# ADR-0004: Contracts before modules, not all backend before feedback

- Status: LOCKED (P01, 2026-10-02)
- Source: handoff §2 ADR-04.

## Decision

Lock foundation contracts first (P01 → `contracts/v1/`). Implement backend
vertical slices, integration-test them, expose additive API/client types, and
register capabilities only after acceptance. Do not wait for every enterprise
feature before validating the basic invoice→payment→bank flow. Executable API
journeys are required evidence in each stage even though the frontend redesign
is out of scope.

## Consequences

- A contract change carries `contract_version`, compatibility notes, dependent
  task IDs, and migration impact; the controller pauses affected workers,
  merges the contract update first, and workers rebase/revalidate (handoff
  §3.5).
- Workers may not invent a competing contract because the locked one is
  inconvenient (e.g. no second payment-allocation shape in AP).
