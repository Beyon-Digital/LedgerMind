# ADR-0003: One accounting truth, versioned projections

- Status: LOCKED (P01, 2026-10-02)
- Source: handoff §2 ADR-03, §6.6, §18.

## Decision

The immutable accounting event stream remains the source of accounting truth.
A **book-aware posting adapter** projects events into versioned read models:
`book_journals`, `book_journal_lines`, `book_account_balances`. The existing
ledger projection stays as the primary-book compatibility projection — it is
not an independent writable ledger.

A posting transaction atomically writes, in ONE tenant transaction: the event,
canonical book projections, the primary-book compatibility projection where
applicable, the business document transition, the command receipt, the audit
outcome, and outbox rows.

## Consequences

- Secondary-book posting stays disabled until primary-book replay parity and
  book filtering are proven (E02).
- Secondary-book-only adjustments must never alter
  `chart_of_accounts.current_balance` or the legacy primary ledger response.
- Replay rebuilds projections only — no provider calls, emails, payment
  intents, or AI execution (distinct `ReplayContext`).
- Primary/legacy parity is proven by exact per-account/currency totals and
  lineage checks in P07/P11, not by eyeballing.
