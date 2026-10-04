# O02 — Contract impact

## Capability mapping (§8.1 fixed vocabulary)

§8.1 already defines every token this lane consumes — **no vocabulary
extension needed**:

| Command (`command_name`) | v1 capability |
|---|---|
| `procurement.budget.create` / `close` | `policy:manage` |
| `procurement.requisition.create` / `submit` / `cancel` / `retry_reserve` / `convert` | `bill:draft` |
| `procurement.requisition.decide` | `bill:approve` (SoD `requester_neq_approver` enforced inside P10) |
| `procurement.po.create` / `submit` / `cancel` / `retry_commit` | `bill:draft` |
| `procurement.po.decide` | `bill:approve` (SoD as above) |
| `procurement.receipt.record` | `bill:draft` |
| `procurement.receipt.decide_tolerance` | `bill:approve` |
| `procurement.po.mark_billed` | `bill:post` |
| `procurement.po.mark_paid` | `payment:record` |
| reads (`get/list` requisitions, POs, receipts, budgets) | `party:read` |

Rationale: requisition→PO→receipt is the *drafting* half of the bill
lifecycle — the same actors who draft AP bills draft procurement documents —
so it reuses `bill:draft`; approval authority is `bill:approve` (P10 SoD);
`mark_billed`/`mark_paid` are the O04/C05-facing stage transitions reusing
`bill:post`/`payment:record`. Budgets are spend policy → `policy:manage`.
Reads stay on `party:read` (same gate as C04 statement reads). If the
controller prefers dedicated `procurement:*` tokens later, the mapping is a
one-line change per `service.rs` gate — no data-model impact.

## Scope (§8.2 perimeter)

All capabilities map onto existing perimeter scopes — no new scope names:
`bill:draft`/`bill:post`/`payment:record` ← `ledger:write`; `bill:approve` ←
`invoice:approve`; `policy:manage` ← `workspace:write`; `party:read` ←
`ledger:read`.

## Tables vs. the generic §11.3 primitives

`proc_*`-prefixed, not the unprefixed §11.3 narrative names:

| §13.2 concept | O02 table |
|---|---|
| budget / reservation authority | `proc_budgets` (+ `proc_budget_events` stage journal) |
| requisition | `proc_requisitions` (+ `_lines`, `_events`) |
| purchase order (commitment) | `proc_purchase_orders` (+ `_lines`, `_events`) |
| receipt / return / service acceptance | `proc_receipts` (+ `_lines`, `_events`) |
| external dedupe refs (bill/payment links for O04/C05) | `proc_link_refs` |

## Idempotency / dedupe surface

- `proc_receipts.dedupe_key` = `receipt:{entity}:{po}:{doc_kind}:{ref_norm}`
  (UNIQUE) — duplicate receipt identity dedupes at the uow layer.
- `proc_link_refs` UNIQUE `(entity_id, po_line_id, ref_kind, ref)` with
  `ref_kind ∈ {INVOICE, SETTLEMENT}` — the seam where O04 bill-matching and
  C05 payment-linking dedupe; identity check runs **before** residual
  headroom so replays dedupe instead of failing on stale bounds.
- `proc_budget_events.dedupe_key` per stage transition — replay never
  double-moves a stage.

## No ledger contract impact

PO approval emits **zero** `book_journals` rows (proven by test) — the
commitment is procurement-domain state only. Journals appear downstream via
C04 bill posting / C05 settlement, unchanged.
