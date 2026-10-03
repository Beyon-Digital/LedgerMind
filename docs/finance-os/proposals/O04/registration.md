# O04 — registration: procurement/stock/bill 2-way + 3-way matching

Lane: `operations-integration` · Exclusive resource: `procure-to-pay-integration`

## What this lane ships

`apps/core/src/finance/procurement/matching/` — the match-ledger adapters
that wire O02 procurement rails to C04 payables (and O03 inventory on the
stock-fold edge). Deliverables per handoff §13.2/§13.3 + §25:

- **2-way matching** (`TWO_WAY`): a bill line names its PO line; the adapter
  FIFO-allocates the line's posted `GOODS_RECEIPT`/`SERVICE_ACCEPTANCE`
  receipt quantity.
- **3-way matching** (`THREE_WAY`): a bill line names its PO line *and*
  explicit `receipt_line` quantities.
- **No double-billing**: `proc_match_consumptions` is the append-only
  billed-quantity ledger; every apply bounds against it under sorted
  `FOR UPDATE` locks (bill → POs → PO lines). A racing second bill on
  consumed quantity can only fail (`INSUFFICIENT_RESIDUAL /
  billable_exceeded:{id}`).
- **Partial / return / over-receipt**: partial bills consume partial
  quantity; `RETURN` receipts shrink the billable remainder; a
  `PENDING_TOLERANCE` O02 receipt funds nothing until its own decision
  posts (decide-time re-derivation).
- **Policy tolerance, explicit**: `proc_match_policies` (book-scoped or
  entity-wide, `policy:manage` versioned). Inside → `APPLIED` with
  variance recorded (audited pass). Outside → `PENDING_TOLERANCE` +
  required `procurement.match_tolerance` WorkItem; `match.decide`
  (approver-side `bill:approve`) re-derives availability under fresh
  locks and applies or rejects terminally. No silent pass.
- **Stock fold adapter** (`match.receive`, `journal:post` + posting
  scope): POSTED goods receipt → `PURCHASE_RECEIPT` source document +
  `inv_stock_movements` folds (DR inventory / CR GRNI) — deduped on
  `proc-receipt:{id}` external ref + deterministic source-line ids.
- **Tie-out** (`match.tie_out`, `party:read`): accrued receipt value at
  commitment basis vs billed relief at bill basis → expected GRNI ==
  GL GRNI — the C08 tie-out surface.

## Commands (all through `uow::execute`)

| command_type | capability | posting scope |
|---|---|---|
| `procurement.match.policy.set` | `policy:manage` | — |
| `procurement.match.apply` | `bill:approve` | — |
| `procurement.match.decide` | `bill:approve` | — |
| `procurement.match.receive` | `journal:post` | `{accounting_date, book_ids:[book]}` |
| `procurement.match.get` | `party:read` | — |
| `procurement.match.tie_out` | `party:read` | — |

## Controller wiring needs

**One line** (the only shared-surface edit this lane requires):

```rust
// apps/core/src/finance/procurement/mod.rs — in the `pub mod` list:
pub mod matching;
```

After that line lands, `matching/mod.rs` compiles under
`finance::procurement` exactly as the `#[path]`-included test build
proves it (the test wrapper re-exports the parent's public vocabulary
so `super::*`/`super::super::*` paths resolve identically).

No other shared surfaces are touched: no router, no `ledger/command.rs`,
no `db/routing.rs`, no lockfiles, no CI, no `migrations.json` /
`TASKS.md` / `progress.json` edits (this file is the request channel).

## Migration id request — tenant_template `000139`

`migrations/m20261003_0000ALLOCATE_create_finance_procurement_matching.{rs,sql}`

- Tables: `proc_match_policies`, `proc_match_links`, `proc_match_lines`,
  `proc_match_consumptions`, `proc_match_events` (+ guard triggers).
- Cross-lane FKs: `proc_match_links.bill_id → ap_bills`,
  `.header_id → commercial_headers_v2`,
  `proc_match_lines.{po_id → proc_purchase_orders, po_line_id →
  proc_po_lines, bill_line_id → commercial_lines_v2}`,
  `proc_match_consumptions.{receipt_line_id → proc_receipt_lines}`.
  Ordering: must land after `000128` (C04) / `000136` (O02) — current
  head already integrates both, so `000139` is safe.
- Idempotent DDL (`IF NOT EXISTS`/`OR REPLACE` throughout; partial
  unique index uses `IF NOT EXISTS`); no `CREATE INDEX CONCURRENTLY`.
- Canonical SQL byte-identical under the module and `include_str!`ed as
  `matching::ddl::TENANT_DDL` (the container suite boots that constant).

## Deferred-by-design

- **No un-bill path**: consumption is permanent once applied (the
  `proc_match_consumptions` append-only trigger makes the fact
  un-editable). A voided/cancelled bill keeps its consumption —
  C06/corrections owns reversal flows. Documented in
  `contract-impact.md`.
- **Service-acceptance 2-way funding**: `SERVICE_ACCEPTANCE` receipt
  lines fund matches identically to `GOODS_RECEIPT` lines (the
  three-way path names them explicitly).
- **`match.decide` decision vocabulary** is `APPROVE|REJECT` (mirrors
  `receipt.decide_tolerance`).

## Test surface

`apps/core/tests-container/tests/finance_procure_to_pay.rs` — 14
container tests (see `evidence.md` for executed/failed/skipped counts
and the exact assertions).
