# ADR-0009: Advanced scope is feature-gated, not faked

- Status: LOCKED (P01, 2026-10-02)
- Source: handoff §2 ADR-09, §22.

## Decision

Implement primary-book, functional-currency SME behavior first. Secondary
books, full FX, consolidation, recognition policies, jurisdiction filing,
external money movement, and arbitrary extension execution each have separate
acceptance and activation gates. A rejected `FEATURE_UNAVAILABLE` is
preferable to an incomplete financial calculation.

## Consequences

- Every capability claims maturity explicitly; an unimplemented or unactivated
  capability returns `FEATURE_UNAVAILABLE` and is absent from
  `/capabilities`.
- Sandbox adapters and deterministic fakes do not constitute live capability;
  production activation is a separate reviewed milestone (R03).
- Gate tasks (P12, G02, O06, E08, R03) require independent review evidence in
  addition to passing tests; downstream tasks stay blocked until accepted.
