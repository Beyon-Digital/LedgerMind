# C03 — Contract impact

## Capability mapping (§8.1 fixed vocabulary)

§8.1 defines no receivables-scoped tokens; C03 maps onto the closest existing
verbs (v1 contract). Proposed future split for the capability vocabulary is
recorded here for the controller, **not** assumed by the code:

| Command | v1 capability | Proposed dedicated token |
|---|---|---|
| `open_item.materialize` | `invoice:issue` | `ar:item` |
| `allocation.apply` (RECEIPT) | `payment:record` | `ar:allocate` |
| `allocation.apply` (CREDIT_NOTE) | `invoice:correct` | `ar:allocate` |
| `allocation.reverse` | `payment:reconcile` | `ar:reconcile` |
| `open_item.write_off` | `journal:adjust` | `ar:writeoff` |
| `open_item.dispute` / `resolve_dispute` / `promise` / `close` | `payment:record` | `ar:collections` |
| `quote.convert` | `invoice:draft` | `ar:convert` |
| reads | `party:read` | `ar:read` |

## Scope (§8.2 perimeter)

The open-item lifecycle reuses the **document** perimeter:
`invoice:approve` / `receivables:own` + `invoice:approve` — same as C02's own
issue/correct commands. No new scopes are introduced.

## Tables vs. the generic §11.3 primitives

The lane ships `ar_*`-prefixed tables, not the unprefixed
`open_items`/`settlements`/`allocation_events` names §11.3 uses narratively —
C04 (payables) and C05 (reconciliation) build sibling/related primitives and
unprefixed names would collide or over-couple lanes now. Mapping:

| §11.3 concept | C03 table |
|---|---|
| open item | `ar_open_items` |
| settlement source | `ar_settlement_sources` |
| allocation event | `ar_allocation_events` |
| lifecycle journal | `ar_open_item_events` |
| quote→invoice bound | `ar_document_conversions` |

If the controller wants the shared generic names for a future cross-side
ledger, the rename is mechanical (idempotent migration) — flagged but **not**
recommended: lanes stay independently shippable.

## Bounds stated for downstream lanes

- `commercial_document_payments`: the allocation lane now **owns** writes
  (per the table's own schema comment — "settlement evidence written by the
  receivables allocation lane"). Receipt applications INSERT `RECORDED` rows
  (`settlement_ref = "{source_ref}#{open_item_id}"`); reversals UPDATE the row
  to `REVERSED`. Read-only for every other lane.
- `commercial_document_schedules.state`: **untouched** — the
  `commercial_schedule_guard` forbids leaving SETTLED, and the C03 reversal
  flow must reopen residual without violating a terminal guard. The item's own
  lifecycle (`ar_open_items`) is the AR truth; schedule stamping stays with the
  installments-aware settlement lane (C05).
- `commercial_document_credits.applied_amount`: **untouched** — C02's
  registration row carries the credit face value; per-application truth lives
  in `ar_allocation_events` (the detail read's applied-total derives from
  APPLY − REVERSAL sums).
- Write-off expense account: `AccountRole::ExpenseDefault` (no BAD_DEBT role
  exists in v1); the distinction is carried by `journal.description` +
  `ar_settlement_sources.kind = 'WRITE_OFF'`.
- Receipt journal: C03 receipts write **no** journal — they are the declared
  settlement arrival fact. The DR cash / CR AR journal is the payments lane's
  (C05), whose lifecycle lets it reconcile receipts independently.
- Multi-currency allocations are rejected (`currency_mismatch`); E01 deferred.
- Book-bound settlements: a settlement carrying `book_id` applies only to
  open items of that book (`book_mismatch`) — a credit's AR-control leg
  already posted in its own book, and a receipt binds to the book of its
  first target. Cross-book clearing needs a transfer journal (E02+).
- Voided credits: `allocation.apply` locks the credit's header `FOR UPDATE`
  and requires `ISSUED` — a voided credit can never back new allocations,
  whether or not its settlement row exists. **Boundary:** voiding a credit
  that has *already consumed* allocations does not cascade-reversal them —
  that coordination hook belongs to C02's void path (flagged for the
  controller in `registration.md`); the check here closes the leak for all
  subsequent applies.
- Zero-gross invoices materialize as a no-op (`open_item_id: null`) — the
  document is legal under C02 but collects nothing; no open item exists to
  age, allocate, or settle.
- `ar.dispute` WorkItems (`work_items.item_type = 'ar.dispute'`,
  `source_kind = 'ar_open_items'`, queue `collections`) resolve on terminal
  lifecycle or explicit `resolve_dispute` — `resolve_source_items` semantics.
  Dedupe keys are versioned (`ar-dispute:{item}:{row_version}`) because
  RESOLVED WorkItems are terminal: a reversal that reopens a still-disputed
  item raises a fresh task rather than reopening the resolved row.

## §25 C03 acceptance surface

Commands produce receipts/effects/outbox through `uow::execute` (P06), post
through `documents::posting::commit_journal` (book-aware + period guard, P07),
raise/resolve WorkItems (P10). Detail/list APIs under `party:read` cover the
§25 read-side rows (open-item detail incl. allocation spine + event journal,
settlement detail, list with keyset pagination).
