# O03 — Contract impact

## Capability mapping (§8.1 fixed vocabulary)

The lane consumes only existing §8.1 tokens — no vocabulary extension in
v1:

| Command | v1 capability |
|---|---|
| `item.create` / `update`, `warehouse.create`, `location.create`, `costing_policy.set`, `source_document.register` | `entity:manage` |
| `receipt`, `issue`, `adjust` | `journal:post` (envelope `PostingScope` — book + accounting date) |
| `reserve`, `reservation.release`, `transfer.dispatch` / `receive` / `cancel` | `journal:adjust` |
| reads (`get_item`, `get/list_balances`, `get/list_movements`, `get/list_reservations`, `get/list_transfers`, `get_costing_policy`) | `party:read` |

These are coarse for a new domain: `journal:post` (stock postings are
inventory sub-ledger entries, not GL) gates receipt/issue/adjust, and
`journal:adjust` gates the non-posting stock operations. **Proposal** —
when §8.1 next opens for extension, add `inventory:move` (physical folds),
`inventory:cost` (valuation-affecting folds), `inventory:reserve`, and
`inventory:master`; until then the mapping above keeps the perimeter
unchanged.

## Scope (§8.2 perimeter)

All capabilities map onto existing perimeter scopes — no new scope names:
`entity:manage`/`journal:post`/`journal:adjust` ← `ledger:write`;
`party:read` ← `ledger:read`. Granting capability-name tokens alone does
nothing (perimeter scope gates in `authorization::roles::required_scopes`).

## Tables vs. the generic §11.3/§13.3 primitives

`inv_*`-prefixed, matching the `ap_*`/`ar_*` convention:

| §13.3 concept | O03 table |
|---|---|
| item (+UOM conversions) | `inv_items` (+ `inv_item_uom_conversions`) |
| warehouse / location | `inv_warehouses` / `inv_locations` |
| stock movement (append-only spine) | `inv_stock_movements` |
| valuation layer | `inv_valuation_layers` |
| stock balance | `inv_stock_balances` |
| reservation (+ event spine) | `inv_reservations` (+ `inv_reservation_events`) |
| transfer | `inv_transfers` |
| adjustment | `inv_stock_movements` rows with `kind = 'ADJUST'` + `adjustment_kind` |
| source document / line | `inv_source_documents` / `inv_source_document_lines` |
| costing-policy version | `inv_costing_policies` (`method = 'WEIGHTED_AVERAGE'` enforced by CHECK + service; `version` monotonically increases per (entity, book)) |

## Error vocabulary (§8.3 — no new codes)

Reuses the frozen set: `FORBIDDEN` (reasons
`capability:*`, `qty_not_positive`, `qty_delta_zero`, `value_delta_zero`,
`value_delta_implicit`, `qty_delta_implicit`, `backdated_before_issue:*`,
`reservation_resource_mismatch:*`, `reservation_not_active:*`,
`transfer_not_in_transit:*`, `item_lifecycle_terminal:*`,
`return_issue_offset_required`, `return_issue_reservation`,
`adjustment_item_mismatch:*`, `adjustment_source_outbound:*`,
`stock_policy_disabled:*`, `costing_method_rejected:*`),
`INSUFFICIENT_RESIDUAL` (reasons `insufficient_available:*`,
`insufficient_physical:*`, `insufficient_value:*`,
`reservation_overallocate:*`), `RESOURCE_NOT_FOUND` (items, warehouses,
locations, balances, movements, reservations, transfers, undeclared UOM
conversions, missing active costing policy), `IDEMPOTENCY_CONFLICT`
(replayed command with different spec hash; `command_row_identity`
mismatch on master-data dedupes), `RETRYABLE_CONFLICT` (stock-policy
guard race), `DEPENDENCY_UNAVAILABLE` (storage/decode overflow).
`backdated_before_issue:<date>:<latest-priced-outbound>` is the only
novel *reason* family — it rides the existing `FORBIDDEN` code.

## Precision / rounding (contract `precision-and-rounding.md`)

Quantities `NUMERIC(28,8)`; money `NUMERIC(28,4)` rendered only via
`render::format_money`; unit costs `NUMERIC(28,8)`. Rounding is banker's
(`MidpointNearestEven`): outbound folds take `round4(qty × avg)` with the
full-draw dust rule (a draw emptying the layer removes the whole residual
value); inbound folds take `qty × declared unit cost` rounded to 4dp;
UOM conversion folds must land exactly on the scale-8 grid or refuse.
No binary floats anywhere.

## Backdating (§13.3 normative — reject option)

A movement whose `accounting_date` precedes the latest priced-outbound
movement (`ISSUE`, `RETURN_ISSUE`, `TRANSFER_OUT`) on the same
entity+item+warehouse+location rejects `backdated_before_issue:*` —
until a reviewed revaluation workflow exists, previously posted COGS is
never silently mutated. Equal-date inserts are allowed (commit order
disambiguates).

## Lock order (contract `lock-order-and-transactions.md`)

Inside a posting command tx: entity posting-profile lock
(`FOR UPDATE`/`FOR SHARE` on the profile key, mirroring the commercial
bridge) → stock balance row `FOR UPDATE` → reservation/transfer row
`FOR UPDATE` → P07 account locks inside `posting::commit_journal`
(sorted by account id inside the bridge). Non-posting stock commands
(reserve/release/transfer legs) take only the stock tier. Transfer
receive/cancel locks the transfer row first, then the destination/origin
balance — a single-direction stock-tier order; concurrent
receive-vs-dispatch on disjoint rows cannot invert.

## REST/GraphQL surface

None — the lane is invoked through the command envelope (`command_type`
vocabulary in `registration.md` §4). REST routes, if any, are a
controller decision.
