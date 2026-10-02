# Contract: lock ordering, isolation, and transaction shape (v1)

Locked in P01. Normative source: handoff §5.4, §6.4, §6.5.

## Global lock order (inside one tenant transaction)

```
authorization/operation fence
  → command receipt row
  → period guards (FOR SHARE, sorted by book then period)
  → business aggregates (sorted stable IDs)
  → allocation/stock resources (sorted stable IDs)
  → book heads / account balance rows (sorted)
```

- Posting acquires period rows `FOR SHARE` in the documented order and holds
  them to commit. Close/reopen acquires the same rows `FOR UPDATE` first.
  Never `FOR KEY SHARE` for the period guard; never check-then-lock.
- Calendar edits serialize on the book/calendar guard row in the same order.
- No external network/provider call inside a DB transaction; period-close
  validation happens under locks without network I/O.
- Invariant-sensitive writes (allocation, stock issue, close) use explicit
  locks and/or `SERIALIZABLE` with bounded whole-transaction retries →
  `RETRYABLE_CONFLICT` after the budget. Never retry only the last statement.

## Internal command sequence (§6.4, binding)

authenticate → resolve trusted tenant/entity → validate shape/size → open one
tenant transaction via the unit-of-work adapter → resolve auth/approval
fences → claim idempotency receipt (identical key+payload returns stored
result; different digest → `IDEMPOTENCY_CONFLICT`) → ordered locks → re-read
+ validate versions/policy/ownership/totals/period → build deterministic
`PostingPlan` from the approved source version → invoke ledger
append/projection **in the same transaction** → convert `success=false` into
a rollback error → write business state + journal links + receipt + audit +
outbox → commit once → only then report committed success and dispatch
outbox.

Uncertain commit acknowledgement: resolve by stable receipt/effect identity
from a new connection — do not dispatch a duplicate command or report failure
without checking.

## Read consistency

Multi-SELECT reports use one consistent snapshot (single query or read-only
`REPEATABLE READ`) and record the read cutoff (§6.5, PG refs §24 T01–T03).

## Migration execution constraint

Tenant migrations run inside a surrounding transaction: **no
`CREATE INDEX CONCURRENTLY`** there — use the reviewed maintenance/online
operator path (§18.3). Configure per-operation `lock_timeout` /
`statement_timeout`.
