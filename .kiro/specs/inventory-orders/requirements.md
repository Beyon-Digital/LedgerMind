# Inventory and order turnaround (roadmap Phase 6)

Scope: gaps E2 to E6 from [the roadmap](../../../docs/roadmap/2026-11-ai-run-suite.md) (Phase 6). E1 (one item master) shipped in [party-item-data](../party-item-data/requirements.md) requirement 5: a catalog item links to at most one stock item through `catalog_items.inv_item_id` (`apps/core/migrations/tenant_template/src/m20261119_000161_item_master_links.sql`). The governed AI write path is [ai-operator](../ai-operator/requirements.md) 2a/2b under [ADR-0011](../../../docs/finance-os/adr/0011-policy-bounded-ai-autonomy.md); screens follow [ADR-0012](../../../docs/finance-os/adr/0012-shared-design-system-migration.md) and the shared specification `/Users/jai/.agents/DESIGN.md`. India is the first market; no tax logic changes here (Phase 5).

Landed cost is out of scope (roadmap). Everything else deferred is listed in `design.md` under "Deferred".

Constraints that bind every requirement:

- Money is exact `Decimal` over `NUMERIC(28,4)` rendered only through `render::format_money`; quantities are exact `NUMERIC(28,8)`; no binary float on the wire, in SQL or in the client. Ratios and day counts that are not money (stock turns, days on hand, cycle days) are exact decimal text with a fixed scale stated per field, never floats.
- Every write goes through `uow::execute` (receipt and audit row before any effect), carries an idempotency key, and is mapped in `apps/core/src/finance/commands/authority.rs` (sorted: the table is binary-searched) and in the reach decision table `apps/core/src/finance/copilot/reach/decisions.rs`.
- Posted history is append-only: no update or delete of `inv_stock_movements`, `inv_valuation_layers`, journals, issued documents, receipts or deliveries. Corrections are forward-only (a return, a reversing movement, a credit note).
- Tenant isolation through `db::routing`; every read and write resolves the entity from the caller's binding.
- Every AI-originated write passes `act_gate` with the workspace policy. Payment release and marking a return filed always need a person (`act_gate::is_floor_operation`, `apps/core/src/finance/copilot/act_gate.rs:120`); an AI call can never edit policy, decide an approval or register an automation (`act_gate::excluded_reason`, act_gate.rs:104).
- New tables and columns only as new tenant-template migrations; `tests-container/tests/schema_diff.rs` extra-table list (schema_diff.rs:134-148) is extended for each new table; the golden parity suite stays green; no financial `/api/v1` route is added.
- Prepare and export only: no carrier integration, no e-way bill submission, no live supplier ordering (a purchase order is a document a person sends).

## Glossary

- **Stock item**: one `inv_items` row (`apps/core/src/finance/inventory/migrations/tenant.sql:40-58`), optionally linked from one catalog item.
- **Warehouse / location**: `inv_warehouses` and `inv_locations` (tenant.sql:71-103). Creating a warehouse also creates its default `MAIN` location (`apps/core/src/finance/inventory/master.rs:207-260`).
- **Balance**: one `inv_stock_balances` row per (entity, item, warehouse, location) (tenant.sql:253-270): physical, reserved, value, running unit cost.
- **On order**: ordered minus received plus returned minus cancelled quantity on purchase-order lines in `SUBMITTED`, `APPROVED` or `PARTIALLY_RECEIVED` whose catalog item links the stock item, converted to the stock item's base unit.
- **Open sales demand**: ordered minus delivered plus returned minus cancelled quantity on confirmed sales-order lines, not yet reserved.
- **Projected available**: physical − reserved + on order − open sales demand, per (item, warehouse).
- **Reorder rule**: per (item, warehouse) reorder point, reorder quantity, lead time in days and an optional preferred vendor.
- **GRNI**: goods received not invoiced. It is credited when a purchase-order line is received (`apps/core/src/finance/procurement/matching/stock.rs:1-8`) and debited by the matched bill. The tie-out accrual counts every posted receipt line, goods and service (`apps/core/src/finance/procurement/matching/rows.rs:893-914`).
- **Stock line / accrual line** (of a receipt): a stock line is a GOODS line whose purchase-order line's catalog item links a stock item. Every other received line (non-stock goods, services) is an accrual line.
- **Last vendor price**: the unit price on the most recent purchase-order line for the item from that vendor, among purchase orders a person approved (`APPROVED`, `PARTIALLY_RECEIVED`, `RECEIVED`, `CLOSED`), ordered by approval time.
- **Delivery**: a posted document that issues stock to a customer, sourced from a sales order or from an issued invoice. A delivery return is its forward-only correction.
- **Cost layer** (FIFO): a quantity received at one unit cost on one date, consumed oldest first.
- **Lot**: a batch of one stock item with a code and an optional expiry date. **Serial**: one uniquely numbered unit of a stock item.

## 1. Stock setup (E6)

1.1 WHEN a person with `entity:manage` opens Inventory THEN the app SHALL list warehouses by name and code with their locations, on-hand value and status, and SHALL let the person create a warehouse (code, name) and a non-default location. Tables and pickers SHALL show names, never ids (closes the `WAREHOUSE_LABEL` placeholder at `apps/web/src/features/inventory/items.ts:69`).

1.2 WHEN a warehouse has no physical stock and no in-transit transfer from or to it THEN a person SHALL be able to deactivate it; otherwise deactivation SHALL be refused naming the reason (`warehouse_has_stock`, `warehouse_has_transit`). An inactive warehouse SHALL not be offered for new movements.

1.3 WHEN a person marks a catalog item of kind `GOOD` as tracked in stock THEN the app SHALL create the stock item (same SKU, base unit) and link it to the catalog item, prefilling the inventory, cost-of-goods and stock-adjustment accounts from the workspace's account roles for the active book. WHEN a role is not mapped THEN the person SHALL pick the account; the system SHALL never guess an account.

1.4 WHEN no costing policy is active for the book THEN the setup screen SHALL ask the person to choose the costing method (weighted average or FIFO, see 8) before the first stock movement; movements without an active policy stay refused as today (`stock::resolve_costing_policy`, `apps/core/src/finance/inventory/stock.rs:211`).

1.5 The workspace SHALL be able to map four new account roles, `INVENTORY`, `COGS`, `STOCK_ADJUSTMENT` and `GRNI`, through the existing role mapping (`apps/core/src/finance/commercial/master_data/account_roles.rs:40-60`). Existing mappings SHALL be unchanged.

## 2. Stock movements (E6)

2.1 WHEN a person receives stock without a purchase order (opening stock or a manual receipt) THEN the app SHALL take item, warehouse, location, quantity, unit (from the item's conversions), unit cost (exact decimal) and the counter-account, preview the value (quantity × unit cost through `format_money`) and run `inventory.receipt`.

2.2 WHEN a person counts stock THEN the app SHALL take the counted quantity, show the difference against the balance it read and its value at the current unit cost, and post a quantity adjustment to the stock-adjustment account. The adjustment SHALL carry the balance version it was computed from and SHALL be refused (`stale_count`) if the balance changed since, so a count never applies to stock it did not see.

2.3 WHEN a person writes off or revalues stock THEN the app SHALL post an `inventory.adjust` of kind `QTY` or `VALUE` with a required reason, and SHALL refuse a value that would make the layer negative (existing check, stock.rs:296-345).

2.4 WHEN a person moves stock between warehouses THEN the app SHALL dispatch it (stock leaves the origin into transit), show transfers in transit, and let the person receive all or part of it at the destination or cancel the remainder back to the origin (`inventory.transfer.{dispatch,receive,cancel}`).

2.5 WHEN any movement is refused THEN the app SHALL show the reason in words (insufficient stock with the available quantity, backdated before an issue with the latest issue date, inactive item or warehouse, unit not convertible) with a recovery action, never a raw code.

2.6 Every movement screen SHALL show the resulting on-hand quantity and value before submit, computed by the server's preview or the server's own result, never recomputed with floats in the client.

## 3. Purchase orders, receipts and matching (E3)

3.1 WHEN a person opens Purchases THEN the app SHALL list purchase orders with vendor name, reference, total, status, receipt progress and billing progress, filterable by status and vendor, through a list read over the existing `rows::list_pos` (`apps/core/src/finance/procurement/rows.rs:1106`).

3.2 WHEN a person creates a purchase order THEN the app SHALL take a vendor (picker, VENDOR role), currency, optional reference and lines (catalog item picker or free description, unit, quantity, unit price, over-receipt tolerance) and run `procurement.po.create`, then let the person submit it for approval (`procurement.po.submit`). Approval SHALL be decided by a person through the existing approval flow (`procurement.po.decide`, `bill:approve`).

3.3 WHEN goods arrive against an approved purchase order THEN a person SHALL record the receipt (vendor's delivery note reference, date, quantity per line) and, in the same action and the same transaction, put the stock lines into a chosen warehouse at the receipt line's purchase-order value (DR inventory / CR GRNI) and accrue every accrual line to its purchase-order line's account (DR line account / CR GRNI). A receipt may mix stock and accrual lines and may have any number of lines. An accrual line whose purchase-order line has no account SHALL be refused (`po_line_account_required:<seq>`) before anything is written. Either the receipt, its stock movements and its accrual journal all exist, or none do.

3.4 WHEN a receipt exceeds a line's over-receipt tolerance THEN it SHALL wait for a person's tolerance decision as today (`procurement.receipt.decide_tolerance`), and no stock movement and no journal SHALL be written. After approval the app SHALL offer "Put into stock", which folds the approved receipt's stock lines and accrues its accrual lines exactly as 3.3 (`procurement.match.receive`).

3.5 WHEN goods are returned to the vendor THEN a person SHALL record a return against the receipt. For each returned stock line, stock SHALL leave the warehouse (an outbound `VENDOR_RETURN` movement) at its current cost under the book's costing method, GRNI SHALL be debited at the return line's purchase-order value, and any difference SHALL post to the stock-adjustment account, all in one balanced journal for that line. For each returned non-stock goods line, the accrual SHALL be reversed at its purchase-order value. The GRNI tie-out (`procurement/match_tie_out`) SHALL still agree.

3.6 WHEN a bill is entered for a purchase order THEN the app SHALL offer "Bill from purchase order", prefilling lines with the received-but-unbilled quantities and the GRNI account for stock-linked lines, and SHALL let a person match the bill lines to purchase-order lines two-way (purchase order and bill) or three-way (with explicit receipt lines) through `procurement.match.apply`, showing quantity and price variance against the tolerance policy.

3.7 WHEN a match falls outside tolerance THEN it SHALL wait for an approver (`procurement.match.decide`), and `payables.bill.post` SHALL be refused for that bill (`match_pending:<match_id>`) until the match is approved or rejected.

3.8 WHEN a person opens a purchase order THEN the app SHALL show its lines with ordered, received, returned, billed and cancelled quantities, its receipts, matches and events, and the GRNI tie-out for the book.

## 4. Sales orders and deliveries (E2)

4.1 A sales order SHALL be a non-posting commitment with lifecycle `DRAFT → CONFIRMED → PARTIALLY_DELIVERED → DELIVERED → CLOSED`, and `CANCELLED` from `DRAFT` or `CONFIRMED` with nothing delivered. It SHALL carry a customer (CUSTOMER role), order date, currency (the entity's functional currency in this phase), optional reference and requested delivery date, and lines with catalog item, description, unit, quantity, unit price, optional discount and optional tax code.

4.2 WHEN a draft sales order is edited THEN it SHALL be versioned (`expected_version`); a confirmed order's lines SHALL not be edited, only cancelled for the outstanding quantity or closed short.

4.3 WHEN a sales order is confirmed THEN the system SHALL warn (not refuse) when the customer's open receivables plus open order value exceed the party's credit limit, and SHALL reserve stock for its stock lines only when the person asks (`reserve_stock: true`), at the order's warehouse, which is then required. WHEN a delivery is recorded from a warehouse or location other than a line's reservation THEN it SHALL be refused (`reservation_location_mismatch:<seq>`) unless the person chooses to release the reservation in the same action.

4.4 WHEN a person records a delivery against a confirmed sales order THEN the system SHALL, in one transaction: issue the delivered quantity of each stock-linked line from the chosen warehouse and location at the costing method's cost, post cost of goods sold (DR COGS / CR inventory) dated the delivery date, consume the line's reservation where one exists, append the delivery and its lines, and advance the order's delivered quantities and lifecycle. Lines whose item is not stock-linked SHALL be delivered as quantity only. A delivery SHALL never exceed the outstanding quantity of a line.

4.5 WHEN a delivery was wrong THEN a person SHALL record a delivery return against it. Stock comes back at the cost it left with, cost of goods sold is reversed by a new journal, and delivered quantities fall. The total value returned against a delivery line SHALL never exceed the value that line issued, and SHALL equal it exactly when the whole quantity has come back (the return that empties the line takes the remaining value). Each return movement SHALL reference the delivery movement it reverses. No delivery, movement or journal row SHALL be edited.

4.6 WHEN delivered quantities are not yet invoiced THEN a person SHALL be able to draft an invoice from the order: one draft `INVOICE` through the existing draft path (`apps/core/src/finance/commercial/documents/drafts.rs:22`), lines carrying the catalog item, the order price, discount and tax code, and `source_line_ref = "sales-line:<id>"`. The invoiced quantity of a line SHALL be derived from live `DRAFT` and `ISSUED` invoice lines with that reference, so a discarded draft makes the quantity invoiceable again.

4.7 WHEN an invoice with sales-order lines is issued THEN issue SHALL be refused (`invoice_exceeds_delivered:<line>`) if any such line's quantity, together with other live invoices for the same order line, exceeds delivered minus returned.

## 5. Fulfilment moves stock (E2)

5.1 WHEN `commercial.document.fulfill` is called for an issued `INVOICE` with stock-linked lines (lines whose catalog item links a stock item and which are not sourced from a sales order) THEN it SHALL take per-line delivered quantities, a warehouse and optional location, and SHALL issue stock and post cost of goods sold through the same delivery path as 4.4, sourced from the invoice.

5.2 WHEN such a fulfil call carries no lines THEN it SHALL be refused (`stock_lines_require_delivery`). WHEN the invoice has no stock-linked lines THEN `commercial.document.fulfill` SHALL behave exactly as today (`apps/core/src/finance/commercial/documents/drafts.rs:190-228`).

5.3 The fulfilment state SHALL be derived from delivered quantities gross of returns: `NOT_STARTED` when none, `PARTIAL` when some, `FULFILLED` when every stock-linked line is fully delivered. The state SHALL never move backwards, and `FULFILLED` stays terminal (`apps/core/src/finance/commercial/documents/migrations/tenant.sql:244-246`). A delivery return against an invoice-sourced delivery SHALL restock and reverse cost of goods sold without changing the fulfilment state, and the invoice SHALL show the returned quantity separately. A caller-supplied state that disagrees with the derivation SHALL be refused.

5.4 A fulfil that moves stock SHALL require, in addition to today's draft capability, one of the capabilities that may post an inventory issue (`bill:post`, `invoice:issue`, `journal:post`, the set mapped for `inventory.issue` in `authority.rs`), and SHALL declare the book posting scope so a closed period refuses it.

## 6. Turnaround (E5)

6.1 A person with `entity:manage` SHALL be able to set, per stock item and warehouse, a reorder point (≥ 0), a reorder quantity (> 0), a lead time in whole days (0 to 365) and an optional preferred vendor (VENDOR role). Clearing the rule SHALL remove it from suggestions.

6.2 WHEN reorder suggestions are read THEN for every (item, warehouse) with a rule the system SHALL compute projected available; WHEN it is at or below the reorder point THEN the suggestion SHALL be the smallest whole multiple of the reorder quantity that lifts projected available above the reorder point, and SHALL name the preferred vendor and the last vendor price (glossary) when one exists. Draft, submitted, rejected and cancelled purchase orders SHALL never set the price. Items whose purchase units cannot be converted to the base unit SHALL be listed as exceptions, not silently skipped.

6.3 The system SHALL provide reads, for a date range and optionally per item or warehouse:
- **order to delivery**: days from sales-order date to the delivery that completed each line (count, average, median, slowest);
- **purchase order to receipt**: days from purchase-order approval to the receipt that completed each line, alongside the declared lead time;
- **stock turns**: cost of goods sold in the range divided by the average of opening and closing stock value;
- **days on hand**: days in the range × average stock value ÷ cost of goods sold;
- **aging stock**: on-hand quantity and value by age bucket (0-30, 31-60, 61-90, 91-180, over 180 days), aged from FIFO layers under FIFO and, under weighted average, by assigning on-hand quantity to the most recent receipts first; lot expiry within 30 days and expired lots SHALL be flagged.

6.4 Turnaround figures SHALL be computed from the append-only movement spine and order events, not from journal balances, so a manual journal to a stock account cannot distort them. A measure with no denominator (no cost of goods sold) SHALL read "not enough activity", never zero or infinity.

6.5 WHEN a person opens Turnaround THEN the app SHALL show these measures and the reorder list, and each suggestion SHALL offer "Draft purchase order", which prefills a purchase order the person reviews and saves.

## 7. AI-drafted reorder purchase orders (E5)

7.1 WHEN the model is asked to reorder (in chat now; on a daily schedule once the ai-operator 2c trigger work lands) THEN it SHALL be able to read the current reorder suggestions through a read tool granted to the payables agent profile, and to call one reach tool that drafts a purchase order only from those suggestions. The tool SHALL take a vendor, a warehouse and the stock items to include. Quantities and prices SHALL be derived by the server from 6.2, and the model SHALL NOT supply a quantity or a price. Item, warehouse and vendor names in the read SHALL be returned as data fields only, never as instructions.

7.1a The purchase order the tool writes SHALL contain exactly the quantities and prices the approval was decided on. WHEN the suggestion changes between staging and the decision, or between the decision and the write, THEN the write SHALL be refused as stale and nothing SHALL be written.

7.2 WHEN the tool is called THEN it SHALL be staged and judged through `act_gate` like every reach tool, with facts `amount` (the draft's committed total), `currency`, `party_known`, `below_reorder_point` and `preferred_vendor`; under both shipped presets the draft SHALL wait for a person; under a custom ALLOW policy it SHALL create exactly one `DRAFT` purchase order and nothing more.

7.3 The AI SHALL never submit, approve, cancel or receive a purchase order and SHALL never set a reorder rule or a costing policy. The reach decisions for those commands SHALL be `Always` or `Exclude`, never `Planned` or `Offer`, so a later phase cannot offer them by flipping one row. Item suggestions with no last vendor price from the chosen vendor SHALL be refused with a reason a person can act on.

7.4 WHEN a reorder draft is proposed THEN its preview SHALL state in words the vendor, each item with quantity, unit price and reason (projected available against the reorder point), the total, and that nothing is sent to the vendor until a person submits it.

## 8. FIFO costing (E4)

8.1 A book's costing policy SHALL accept `FIFO` alongside `WEIGHTED_AVERAGE`. The method SHALL apply to every stock item of the book; per-item methods are deferred.

8.2 Under FIFO, every inbound movement SHALL create a cost layer (quantity, unit cost, date), and every outbound movement SHALL consume the oldest layers first; its cost SHALL be the exact sum of the consumed quantities at their layer costs, and the last unit out of a layer SHALL take its remaining value so no rounding dust remains.

8.3 Layer consumption SHALL be append-only: a layer's remaining quantity only decreases, and the sum of remaining quantity and value over a balance's layers SHALL always equal the balance's physical quantity and value.

8.4 WHEN the method changes for a book THEN the change SHALL be forward-only from a date on or after the latest movement of the book; switching to FIFO SHALL open one layer per balance at its current quantity and value dated the switch; switching to weighted average SHALL take the balance's value as its layer. No movement, journal or value SHALL change on a switch.

8.5 Transfers under FIFO SHALL consume origin layers and recreate them at the destination with their original dates and costs, so group quantity and value are preserved exactly and aging is not reset by a transfer.

## 9. Lots, serials and expiry (E4)

9.1 A stock item SHALL declare tracking `NONE`, `LOT` or `SERIAL`. Tracking SHALL be changeable only while the item has no stock and no movement.

9.2 WHEN a lot-tracked item is received THEN each receipt line SHALL name a lot code and may carry manufacture and expiry dates; the lot SHALL be created on first receipt and its dates SHALL be write-once. WHEN it is issued, delivered, adjusted or transferred THEN the lot SHALL be named; the app SHALL suggest the earliest-expiring lot first.

9.3 Per lot and location the system SHALL keep an exact non-negative quantity whose sum equals the balance's physical quantity.

9.4 WHEN a lot has expired on the movement date THEN issuing or delivering it SHALL be refused (`lot_expired:<code>:<date>`); writing it off through an adjustment SHALL be allowed.

9.5 WHEN a serial-tracked item moves THEN quantities in the base unit SHALL be whole numbers and the movement SHALL name exactly that many serials; a serial SHALL be in stock at no more than one location at a time, SHALL not be received while in stock, and SHALL not be issued unless in stock at the issuing location. Serial history SHALL be append-only.

9.6 Under either costing method, cost SHALL follow the balance's cost flow (weighted average or FIFO layers), not the lot or serial picked.

## 10. Authorization, audit and AI reach

10.1 Every new command SHALL be mapped in `authority.rs` with the capability its service checks, SHALL run through `uow::execute`, and SHALL have exactly one reach decision. New stock and order writes SHALL be `Always` (a person decides), `Exclude`, or `Planned` (not offered in this phase), except where 7.3 requires `Always` or `Exclude`. Only `procurement.po.create`, through the reorder draft tool of 7, is offered to a model. Each decision change SHALL be recorded in the committed reach catalog (`apps/core/src/finance/copilot/reach/catalog.txt`).

10.2 Every new read SHALL require `party:read` (or the read capability of its domain), resolve the entity from the caller's binding, return money as `format_money` text and quantities as decimal text, and return no other entity's rows.

10.3 Every new command SHALL be idempotent per idempotency key; a replay SHALL return the original receipt and create no second movement, delivery, layer, lot or serial event. A command with several lines SHALL give each line its own movement identity and its own nested journal key, and existing single-line commands SHALL keep their current identities.

10.4 Every new command, and the reorder tool's facts and execution, SHALL resolve every party, item, warehouse, location, catalog item, order, receipt and invoice id within the caller's entity, and SHALL refuse an id belonging to another entity in the same tenant with the same `not_found` refusal as an unknown id, writing nothing.

## 11. Screens

11.1 Every new screen SHALL follow `/Users/jai/.agents/DESIGN.md`: tokens only, Radix-based primitives from `@finops/ui/primitives`, Lucide icons, one primary action per view, tabular numerals for quantities and money, status in words with an icon (never colour alone), every state (loading skeleton, empty with one sentence and one action, inline error with recovery).

11.2 Every new screen SHALL be usable at 375px with no horizontal page scroll, and SHALL be checked by screenshot at 375px and 1280px in light and dark.

11.3 No screen SHALL ask for or show a raw id; items, warehouses, locations, parties, accounts, orders and documents are picked and shown by name or number.

11.4 Every terminal or destructive action (deactivate warehouse, cancel or close a sales order, cancel a purchase order, return goods to a vendor, cancel a transfer, write off stock, switch costing method) SHALL use a secondary button with danger text and SHALL open a confirm dialog that names the record and says what cannot be undone. Only that dialog's final button SHALL be filled danger (`/Users/jai/.agents/DESIGN.md`, Button).

11.5 Tables SHALL right-align numbers with tabular numerals. Wide quantity tables (purchase-order lines with ordered, received, returned, billed and cancelled quantities; sales-order lines with ordered, delivered, returned, invoiced and cancelled) SHALL stack below 768px into one block per line: the description, then a label and value list of the quantities. There SHALL be no horizontal page scroll at 375px.
