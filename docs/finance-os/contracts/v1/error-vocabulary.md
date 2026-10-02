# Contract: error vocabulary and status mapping (v1)

Locked in P01. Normative source: handoff §17.2. Applies to all
`/api/v2/finance/*` responses and internal domain results.

## Codes

`UNAUTHENTICATED`, `FORBIDDEN`, `RESOURCE_NOT_FOUND`, `VERSION_CONFLICT`,
`IDEMPOTENCY_CONFLICT`, `PERIOD_CLOSED`, `UNBALANCED_POSTING`,
`INVALID_CURRENCY`, `RATE_REQUIRED`, `INSUFFICIENT_RESIDUAL`,
`APPROVAL_REQUIRED`, `APPROVAL_STALE`, `WRITE_IN_PROGRESS`,
`OUTCOME_UNKNOWN`, `FEATURE_UNAVAILABLE`, `DEPENDENCY_UNAVAILABLE`,
`RETRYABLE_CONFLICT`.

## Envelope

Every error response carries a machine-readable `code` (this vocabulary), a
safe `reason`/`field` code where applicable, and the next permitted action.
Never secrets, stack traces, or raw provider request bodies. Clients match on
`code`, never on message strings.

## Semantics

- `202 Accepted` means accepted/queued — never committed.
- `409` alone is not `WRITE_IN_PROGRESS`; distinguish `VERSION_CONFLICT`,
  `IDEMPOTENCY_CONFLICT`, `RETRYABLE_CONFLICT` explicitly.
- `OUTCOME_UNKNOWN` is a real terminal-for-now state for external effects;
  it is never silently retried as a fresh operation (ADR-0006).
- `Ok(...)`/`success=false`: a domain result with `success=false` becomes a
  rollback-triggering domain error before any enclosing business transaction
  can commit — the `db::routing::with_tenant_connection` commit-on-Ok wrapper
  must not see `Ok` when the inner result failed (handoff §1.1).
- Internal (non-HTTP) domains return the same vocabulary as typed errors; the
  HTTP status mapping lives in the API adapter only.
