# O04 — contract impact

## New command surface (additive, no contract version bump — new ops only)

| op | contract |
|---|---|
| `procurement.match.policy.set` | `{book_id?, price_tolerance_pct, qty_tolerance_pct}` → `{policy}` |
| `procurement.match.apply` | `{bill_id, lines:[{bill_line_id, po_line_id, mode, allocations:[{receipt_line_id, qty}]}]}` → `{match, lines, work_item_id}` |
| `procurement.match.decide` | `{match_id, decision: APPROVE\|REJECT, reason?}` → `{match, lines, work_item_id}` |
| `procurement.match.receive` | `{receipt_id, warehouse_id, book_id, accounting_date, offset_account_number, lines:[{receipt_line_id, item_id, location_id?, uom?, unit_cost?}]}` → `{receipt_id, source_document_id, movements, bound_lines}` — the only matching command declaring a `posting` scope |
| `procurement.match.get` | read → `{link, lines, consumptions}` |
| `procurement.match.tie_out` | read → `{accrued_receipt_value, billed_po_basis, billed_bill_basis, unbilled_accrual, expected_grni_balance, gl_grni_balance, agrees}` |

## Vocabularies

- `match.status`: `PENDING_TOLERANCE | APPLIED | REJECTED` (terminal set = last two).
- `match.mode`: `TWO_WAY | THREE_WAY`.
- `match.line.tolerance_state`: `WITHIN | BREACH`.
- `match.event.kind`: `APPLIED | PARKED | RESOLVED_APPROVE | RESOLVED_REJECT`.
- `work_items.item_type` addition: `procurement.match_tolerance`
  (required, dedupe_key `proc-match-tolerance:{match_id}`, queue `procurement`).

## Failure reasons (17-code vocabulary, `ProcurementError`)

- `FORBIDDEN`: `capability:*`, `bill_not_matchable:{lc}`,
  `bill_already_matched:{bill_id}`, `bill_line_duplicated`,
  `declared_qty_invalid`, `po_bill_party_mismatch:{party}`,
  `po_bill_currency_mismatch:{ccy}`, `po_bill_book_mismatch:{book}`,
  `po_not_matchable:{lc}`, `po_fully_billed`, `receipt_line_unknown`,
  `receipt_line_foreign`, `receipt_line_unbound`,
  `receipt_line_duplicated`, `receipt_allocations_required`,
  `allocation_qty_invalid`, `receipt_not_posted`,
  `receipt_not_stockable:{RETURN}`, `match_not_pending:{status}`,
  `decision_invalid:{v}`, `lines_required`
- `RESOURCE_NOT_FOUND`: `ap_bills`, `bill_line`, `proc_po_lines`,
  `proc_purchase_orders`, `proc_receipts`, `proc_match_links`
- `INSUFFICIENT_RESIDUAL`: `billable_exceeded:{po_line_id|receipt_line_id}` —
  the double-billing/shortage signature; also the racing-apply loser's
  reason.

## Normative behaviors

- **Lock ordering** (P07): `ap_bills FOR UPDATE` → POs sorted by `po_id`
  `FOR UPDATE` → each PO's lines `FOR UPDATE` sorted by `po_line_id`;
  inside `match.receive`: inventory profile lock → balance locks via
  `movements::receipt`. Period `FOR SHARE` locks land in the uow (posting
  scope on `match.receive` only).
- **Idempotency**: match identity derives `sha256("…/match/v1"\0entity:bill)`
  — one match per bill, replay-convergent; `mark_billed` dedupes on
  `invoice_ref = "bill:{bill_id}"`; stock fold dedupes on
  `proc-receipt:{receipt_id}` + deterministic source-line ids.
- **Money**: `NUMERIC(28,4)` rendered via `render::format_money`;
  quantities `NUMERIC(28,8)`; percents `NUMERIC(9,6)` (variance pcts
  saturate at the column ceiling — always a breach, never an overflow).
- **Return handling**: `RETURN` receipts shrink `net_received`, hence
  `billable` — no consumption rows are ever written for return docs.
- **No un-bill**: consumption is append-only and permanent; reversal is
  the corrections lane's scope (see registration.md).

## Capability mapping notes (§8.1 fixed vocabulary)

- `match.apply`/`match.decide` → `bill:approve`: the matching decision
  *is* an approval surface (tolerance breaches resolve only through an
  approver's command — same actor-class as `receipt.decide_tolerance`).
- `match.receive` → `journal:post`: it posts a goods-receipt fold
  journal, so it also declares `posting` scope like every
  journal-writing command.
- `match.policy.set` → `policy:manage`; reads → `party:read`.
