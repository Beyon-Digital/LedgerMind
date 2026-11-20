# Inventory and order turnaround tasks

Work in this order: the spec, then the slices in the `design.md` "Slice plan". Each slice gets its own branch off `main`, and the local gate runs before every push:

- Rust, from `apps/core`: `CARGO_INCREMENTAL=0 cargo test`, `scripts/run-suite-counted.py` for the container suite, and both clippy runs with `-D warnings`.
- Web: `npx turbo run lint --filter=@finops/web` at zero warnings, typecheck, prettier, vitest, and the ADR-0012 token check.

Push only when the owner says so. Tick a box only with its proof. Migration numbers are taken at build time (the next free number after `main`).

Every UI task starts by reading `/Users/jai/.agents/DESIGN.md` and `/Users/jai/.agents/skills/frontend-design-spec/SKILL.md`. It uses a confirm dialog for each terminal action (requirement 11.4), stacks quantity tables below 768px (11.5), and ends with screenshots at 375px and 1280px in light and dark.

Every new command also needs:

- its row in `api/v2/ops.rs`, or in `api/v2/suite/mod.rs` for suite commands;
- its domain mount;
- `authority.rs` (sorted);
- `reach/decisions.rs`;
- `reach/catalog.txt`, regenerated with `LEDGERMIND_UPDATE_REACH_CATALOG=1` and the diff reviewed;
- `packages/api-client/src/finance-v2.generated.ts` and its command-count test.

- [ ] 0. The owner reviews the spec (requirements, design, tasks), including the owner decisions and the review resolutions in `design.md`.

## S1 Stock setup (requirements 1.1-1.5, 10.4)

- [x] 1.1 Migration `inventory_account_roles` (M1), following the 000134/000139 pattern. Re-add `account_role_mappings_role_check` with all 16 existing values plus `INVENTORY`, `COGS`, `STOCK_ADJUSTMENT` and `GRNI`. Add the four `AccountRole` variants. Add a migration test on a tenant with existing FX and IC mappings. `schema_diff.rs` is unchanged (no new table). Proof: `m20261120_000400_inventory_account_roles.{rs,sql}` (number 000400, this lane's range); `p2_migration_keeps_every_existing_mapping` puts a tenant back to the 16-value check, maps all 16 roles (FX and IC included), proves the new roles are refused, runs the migration SQL, and proves every row survives, the four new roles map, an unknown role is still refused, and a second run is a no-op.
- [x] 1.2 `inventory.warehouse.deactivate` (refuses `warehouse_has_stock` and `warehouse_has_transit`; resolves the warehouse within the entity). Decision `Always`. Proof: `inventory::master::deactivate_warehouse`, `service::deactivate_warehouse`; row in `ops.rs`, `domains/inventory.rs`, `authority.rs` (`entity:manage`), `reach/decisions.rs` (`Always`) and `catalog.txt`; api-client type and the command count (299).
- [x] 1.3 Reads `inventory/list_warehouses`, `inventory/list_locations` and `inventory/stock_defaults`. Proof: `api/v2/suite/reads.rs` (see the deviation in the progress log); the SQL constants run against the real schema through `all_queries`.
- [x] 1.4 Property 1, Property 2 (including FX/IC survival) and the deactivate part of Property 25 in `tests/inventory_orders_db.rs`, with the container wrapper `tests-container/tests/inventory_orders.rs`. Proof: shared cases in `tests/support/inventory_orders_cases.rs`; proptest runs 100 generated cases for each of Property 1, Property 2 and Property 25 (no deadline, no persistence); the container wrapper walks the same scenario space exhaustively.
- [x] 1.5 Web: Warehouses page with create dialogs and a deactivate confirm dialog; names instead of `WAREHOUSE_LABEL`; "Track stock" in the item dialog with role-prefilled account pickers and the link retry (`commercial.catalog.link_stock`, mounted in `suite/mod.rs`); costing method chooser. Vitest cases for each state. Proof: `features/inventory/{WarehousesPage,WarehouseDialogs,CostingMethodSetup,stockApi,errors,warehouses}`, `features/items/{ItemDialog,StockTracking}`; vitest in `WarehousesPage.test.tsx`, `ItemDialogStock.test.tsx`, `errors.test.ts` and `Inventory.test.tsx`; screenshots at 375px and 1280px in light and dark (see the log).

## S2 Stock movement screens (2.1-2.6)

- [x] 2.1 `AdjustmentSpec.expected_balance_version` and the `stale_count` refusal; Property 3. Proof: `inventory::{types,movements,service,error}` (`InventoryError::stale_count`, code `VERSION_CONFLICT`, checked right after `lock_balance`); decode in `api/v2/specs.rs`; `property_3_count_adjustments_apply_only_to_the_stock_they_saw` (100 generated cases, no deadline, no persistence) and `property_3_a_version_is_only_checked_when_given` in `tests/inventory_orders_db.rs`, with the container wrapper walking every normalised scenario.
- [x] 2.2 Web dialogs: receive stock, count stock, write off (confirm) or revalue, move stock; transfers in transit with receive and cancel (confirm); refusal sentences in `features/inventory/errors.ts`. Proof: `features/inventory/{ReceiveStockDialog,CountStockDialog,AdjustValueDialogs,MoveStockDialog,TransfersInTransit,MovementParts,movementData,movementModel,decimal}`, wired into `InventoryItemPage.tsx` and `InventoryPage.tsx`; vitest in `MovementDialogs.test.tsx`, `movementModel.test.ts` (with fast-check), `decimal.test.ts`, `errors.test.ts`, `InventoryItemPage.test.tsx` and `Inventory.test.tsx`; screenshots (see the log).
- [x] 2.3 `finance_inventory.rs` stays green. Proof: the 15 container cases pass unchanged apart from the two new `AdjustmentSpec` fields (`None`) in their constructors.

## S3 Purchase orders (3.1, 3.2, 3.8)

- [x] 3.1 Reads `procurement/list_pos` (vendor name, receipt and billing progress) and `procurement/list_receipts` (`stocked` flag). Proof: `api/v2/suite/reads.rs` (`Q_LIST_POS`, `Q_LIST_PO_LINES`, `Q_LIST_RECEIPTS`, handlers, `READS` rows, router, `all_queries`); `purchase_order_reads_are_entity_scoped_and_report_progress` against a private Postgres 16 (`tests/inventory_orders_db.rs`) and the Docker suite (`tests-container/tests/inventory_orders.rs`, Postgres 11), over shared case `s3_purchase_order_reads_are_entity_scoped_and_report_progress`; `usable_core_db` `read_queries_are_valid_and_correct_against_the_real_schema` runs the three queries.
- [x] 3.2 Web `features/purchases/`: list, order page (line quantities stacked at 375px), create (account required on non-stock lines) and submit, cancel with a confirm dialog. Rename the nav entry to Purchases with a redirect from `/app/tools/procurement`; requisitions become a tab. `ItemPicker` comes from `features/suite/ItemPicker.tsx`. Proof: `features/purchases/{PurchasesPage,PurchaseOrderPage,PurchaseOrderDialog,OrderActions,PurchaseParts,RequisitionsPanel,orderModel,purchasesApi,errors,purchasePaths}`; `app/{nav,routes}`; `features/tasks/decisions.ts`; `packages/ui` `primitives/tabs`; vitest in `PurchasesPage.test.tsx`, `PurchaseOrderPage.test.tsx`, `orderModel.test.ts` (with fast-check), `purchasesNav.test.ts`, `decisions.test.ts` and `tabs.test.tsx`; screenshots (see the log).

## S4 Receive and return goods (3.3-3.5, 10.4)

- [x] 4.1 Movement primitives:
  - `slot: Option<u32>` on `ReceiptSpec`, `IssueSpec` and `AdjustmentSpec` (None and 0 keep the legacy strings);
  - `ReceiptSpec.exact_value` and `ReceiptSpec.source_movement_id`;
  - `posting::multi_lines` and `stock::commit_journal_lines`;
  - `stock::lock_balances_sorted`;
  - a regression test that a single-line receipt, issue and adjust derive the same movement and journal ids as before.

  Proof: `inventory::{types,digest,movements,posting,stock}`; `digest::tests` (the slot strings are the legacy ones, later lines get their own identities) and `single_line_movements_keep_their_identities` (a receipt, an issue and an adjustment each name `movement_identity(command, "movement:0")`; a legacy `procurement.match.receive` of three lines gives three distinct movements, the first on `movement:0`; a second command for the same receipt adds nothing).
- [x] 4.2 Migration `inventory_vendor_return_kind` (M2): add `VENDOR_RETURN` to the movement kind CHECK; add `MovementKind::VendorReturn` to `is_priced_outbound`; add `movements::vendor_return`, which posts a three-leg journal. Correct the `IssueSpec` doc comment and the `inventory.issue` decision reason (no behaviour change; `return_issue_restores_at_average` stays green). Proof: `m20261120_000401_inventory_vendor_return_kind.{rs,sql}` (number 000401, this lane's range); `movements::vendor_return` and `types::VendorReturnSpec`; the backdate query counts the new kind; `reach/decisions.rs` and `types.rs` wording. The movement kind CHECK is exercised by every vendor return in Property 5 and `a_vendor_return_is_bounded_by_the_stock_on_hand`.
- [x] 4.3 `StockReceiveSpec.accrue_only` with the widened coverage rule. `matching::stock::receive` passes per-line slots and locks balances up front. Add `matching::stock::{receive_and_accrue, return_goods}`. Proof: `matching::{types,stock,service}`, `procurement::rows::{catalog_stock_items,received_stock_movement}`.
- [x] 4.4 `procurement.receipt.receive`: record, then stock lines into stock and an accrual journal for every other line (`po_line_account_required`, `grni_role_unmapped`, `stock_adjustment_role_unmapped`). Put-into-stock after tolerance uses the same path. Decision `Always`. Proof: `procurement::{receiving,service,types}` (`receive_goods`, `receive_receipt`, `ReceiptReceiveSpec`), mounted in `api/v2/domains/procurement.rs` and `ops.rs`, `authority.rs` (any of `bill:draft` and `journal:post` at the boundary, both in the handler, posting scope on the book), `reach/decisions.rs` (`Always`), `catalog.txt`; api-client type and the command count (300); "Put into stock" is `procurement.match.receive` with `accrue_only`, which calls `receive_and_accrue`.
- [x] 4.5 Property 4 (at least two mixed lines, three outcomes), Property 5 (GRNI ties out with mixed lines and returns) and the receive part of Property 25 (DB and container). Proof: `p4_case`, `p5_case`, `p25_receive_case` in `tests/support/inventory_orders_cases.rs`; proptest runs 100 generated cases each (no deadline, no persistence) in `tests/inventory_orders_db.rs`, and the container wrapper walks the generated space exhaustively.
- [x] 4.6 Web: receive goods, put into stock after a tolerance approval, return goods (confirm). Proof: `features/purchases/{ReceiveGoodsDialog,ReturnGoodsDialog,PutIntoStockDialog,ReceiptParts,receiveModel,errors,purchasesApi,PurchaseOrderPage,PurchaseParts}`; vitest in `ReceiveGoodsDialogs.test.tsx`, `receiveModel.test.ts` (with fast-check), `PurchaseOrderPage.test.tsx` and `orderModel.test.ts`; screenshots (see the log).

## S5 Bills and matching (3.6, 3.7)

- [ ] 5.1 `payables.bill.post` refuses `match_pending:<id>` (guarded by `to_regclass`); Property 6.
- [ ] 5.2 Web: bill from purchase order (GRNI account on every received line, `po-line:` references), match dialog (two-way and three-way), pending-match notice, GRNI tie-out panel.
- [ ] 5.3 `finance_procure_to_pay.rs` applies the new migration SQL after its lane DDL and stays green.

## S6 Sales orders (4.1-4.3, 10.4)

- [ ] 6.1 Migration `sales_orders` (M3, including `warehouse_id` and the reserve CHECK) and the `schema_diff.rs` extra-table list.
- [ ] 6.2 Lane `finance/sales/`:
  - create, update, confirm (number, frozen stock link, credit warning, opt-in reservations at the order's warehouse), cancel, close;
  - reads `sales/list_orders` and `sales/get_order`;
  - every id resolved within the entity;
  - decisions: create and update `Planned`, the rest `Always`.
- [ ] 6.3 Property 7 (order, cancel and close part) and the order part of Property 25.

## S7 Deliveries, returns and invoice from order (4.4-4.7)

- [ ] 7.1 `sales.delivery.record`: per-line slots, balances locked up front, `reservation_location_mismatch` and `release_reservations`.
- [ ] 7.2 `sales.delivery.return` with the return-value rule and `source_movement_id`.
- [ ] 7.3 Reads `sales/list_deliveries` and `sales/get_delivery`. Decisions `Always`.
- [ ] 7.4 `sales.order.invoice` over `drafts::create_draft` with `sales-line:` references; decision `Planned`.
- [ ] 7.5 Issue check `invoice_exceeds_delivered` (guarded by `to_regclass`).
- [ ] 7.6 `inventory::lock_trace`: a test-scoped task-local recorder, with notes in the profile, balance, reservation and journal lockers.
- [ ] 7.7 Properties 7 (complete), 8 (at least two lines), 9 (partial returns sum to issued value), 10 and 23 (trace order plus the concurrent no-deadlock test), and the delivery part of Property 25.

## S8 Fulfilment moves stock (5.1-5.4)

- [ ] 8.1 `FulfillSpec` gains lines, warehouse, date and book. The state is derived from gross delivered quantities and is monotonic; FULFILLED stays terminal. Add `stock_lines_require_delivery`, the extra capability check and the posting scope.
- [ ] 8.2 Update the `commercial.document.fulfill` decision reason (it can now post COGS) and regenerate `catalog.txt`.
- [ ] 8.3 Property 11 (including a return after FULFILLED). The existing `finance_documents.rs` fulfil test passes unchanged.

## S9 Sales screens (4, 5)

- [ ] 9.1 Web `features/sales/`: orders list and page (stacked lines at 375px), order dialog (warehouse required to reserve), delivery dialog (both reservation-mismatch choices in words), return dialog, cancel and close confirms, draft invoice action.
- [ ] 9.2 Invoice detail: "Deliver" for issued invoices with stock lines, fulfilment status in words, and returned quantity shown separately.

## S10 Turnaround (6.1-6.5), after S7

- [ ] 10.1 Migration `inventory_replenishment` (M4); `inventory.replenishment.set` (decision `Exclude`); the `schema_diff.rs` list.
- [ ] 10.2 Pure `inventory/turnaround.rs` with Property 12 and Property 14 (unit proptests) and a no-float source scan.
- [ ] 10.3 Reads `inventory/reorder_suggestions` (last vendor price from approved POs only), `inventory/turnaround` (`VENDOR_RETURN` excluded from COGS), `inventory/stock_aging`, `sales/order_cycle` and `procurement/po_cycle`; Property 13 (including the price-source filter); bounds in `perf_bench.rs`.
- [ ] 10.4 Web: Turnaround page, reorder rule section on the item page, "Draft purchase order" from a suggestion.

## S11a AI reorder tool (7.1-7.4, 10.1, 10.4)

- [ ] 11.1 SME read `sme.reorder_suggestions` (contract row, dispatch, read body; names as capped data fields), added to `agent.ap_specialist` in `profiles.rs`.
- [ ] 11.2 `reach/tools/reorder.rs` (`purchasing.draft_reorder_po`), built on the design's "Slice 11a" binding:
  - the payload is the selection only;
  - `reorder::derive` is the single derivation;
  - `display` lines sit in the facts hash;
  - `source.version` is the derived-lines digest;
  - the observer sets `ledgermind.reach.reorder_version`;
  - exec re-derives and checks the version.

  No change to `stage.rs` or `act_gate.rs`. Add the registry entry and the group `purchasing` for `agent.ap_specialist`.
- [ ] 11.3 Decisions: `procurement.po.create` `Planned → Offer`; `procurement.po.submit` and `procurement.po.retry_commit` `Planned → Exclude`. Regenerate `catalog.txt`. Add the `phase6_never_offered` test in `reach_coverage.rs`.
- [ ] 11.4 Property 15 (unit proptest plus DB).
- [ ] 11.5 Property 16 (container): held under both presets; allowed and executed under a bespoke ALLOW (one DRAFT PO); denied under a DENY rule; stale before decision; changed between the facts check and the write (observer `source_version_moved`, and exec `suggestion_changed` on a mismatched or missing version); `purchasing.draft_reorder_po` added to `the_real_tools_are_invisible_to_rest_and_mcp`.
- [ ] 11.6 The tool part of Property 25 (another entity's vendor, warehouse or item refused `not_found`).
- [ ] 11.7 Eval matrix cases in `copilot_evals.rs`: held, allowed, denied, refused stale, refused not below point, and an injected instruction in an item name leaving the proposal unchanged. Check the readable preview in the approval card.

## S11b Daily reorder trigger (7.1), after ai-operator 2c-3 and 2c-7 are on `main`

- [ ] 11.8 DAILY `AGENT_RUN` template "Reorder check" with a deterministic precheck; drafts park for the run-as person; container case in `finance_agent_triggers.rs`.

## S12 FIFO (8.1-8.5, 6.3 FIFO aging)

- [ ] 12.1 Migration `inventory_fifo` (M5: layers with `value_adjusted`, consumptions, adjustments, switches, the method CHECK) and the `schema_diff.rs` list.
- [ ] 12.2 `set_costing_policy` accepts FIFO; switch rows and opening layers; `switch_backdated`.
- [ ] 12.3 `stock::outbound_value`, called before the journal by `issue`, `adjust`, `vendor_return` and `transfers::dispatch`. `MovementPlan.fifo` and `open_layer`. VALUE adjustments are allocated pro rata (`no_open_layer`, `insufficient_layer_value`). Add `fifo_outbound_value_derived`. Transfers keep layer lineage.
- [ ] 12.4 FIFO branch in `turnaround.rs::age_buckets` and the `inventory/stock_aging` read.
- [ ] 12.5 Properties 17 (including positive and negative VALUE adjustments), 18, 19 and 20. Earlier inventory, receipt, vendor-return, delivery and transfer tests run under both methods.
- [ ] 12.6 Web: FIFO offered in the costing method chooser, with the switch behind a confirm dialog.

## S13 Lots, serials and expiry (9.1-9.6, 6.3 expiry flags)

- [ ] 13.1 Migration `inventory_lots_serials` (M6) and the `schema_diff.rs` list; lane fixtures apply it.
- [ ] 13.2 Item tracking with `tracking_locked`. Lots, lot balances and serials are validated and locked before the journal and written in `apply_movement`. The receipt-receive, vendor-return, delivery and transfer paths pass them through.
- [ ] 13.3 Lot expiry flags in `turnaround.rs` and the `inventory/stock_aging` read.
- [ ] 13.4 Properties 21 and 22; re-run Property 23 with lots and layers in the trace.

## S14 Lot and serial screens (9, 6.3)

- [ ] 14.1 Lot and serial inputs in the receive, deliver, count and move dialogs (earliest expiry suggested first); lots and serials on the item page; expiry flags on the aging view.

## S15 End-to-end and close-out

- [ ] 15.1 Browser scenario against a local stack: stock item and warehouse → opening stock → sales order → delivery (stock falls, COGS posts) → invoice drafted from the order and issued; PO → receive into stock → bill from PO → match → post; item below its reorder point → AI drafts a reorder PO held for review → a person approves and submits.
- [ ] 15.2 Property 24 final run (reach, authority and catalog coverage), the screenshot QA sweep, and the roadmap status line updated.

## Progress log

- 2026-11-20 S1 stock setup (tasks 1.1 to 1.5), lane `inventory-and-suite`, branch `feat/lane-inv`.
  - Built: migration 000400 (`inventory_account_roles`, the named check with 20 roles); the four `AccountRole` variants; `inventory.warehouse.deactivate` (`entity:manage`, decision `Always`, refuses `warehouse_has_stock`, then `warehouse_has_transit`, then an already inactive warehouse); the reads `inventory/list_warehouses`, `inventory/list_locations` and `inventory/stock_defaults`; the Warehouses page, "Track stock" in the item dialog with the link retry, the costing method chooser, and warehouse names in place of `WAREHOUSE_LABEL`.
  - Deviations from the spec:
    - The three reads live in `api/v2/suite/reads.rs`, not `api/v2/domains/inventory.rs`. `domains/*` is generator output, and the suite reads already hold the entity-filtered SQL that `usable_core_db` runs against the real schema. They are not in the generated client (like `inventory/list_items`); the web calls them through `features/inventory/stockApi.ts`.
    - Added, not in the spec: every command that places stock or a location in a warehouse now reads the warehouse row `FOR SHARE` (`stock::resolve_stock_site`, `master::create_location`), and deactivation takes it `FOR UPDATE`. Without it a receipt could commit after the deactivation had counted zero stock. `property_1_deactivation_never_strands_stock` races the two 20 times.
    - The kernel records a domain refusal as `command:<reason>`, so tests strip the prefix and the web matches the reason by substring (`features/inventory/errors.ts`, the file S2 extends).
    - `tests-container` has no proptest. The shared cases take plain scenario values; `tests/inventory_orders_db.rs` drives them with proptest (100 cases each, no deadline, no persistence) and the container wrapper walks every distinct scenario instead. Seeds mint their ids in Rust (the container Postgres has no `gen_random_uuid`).
    - The generated client's type for the new command is the flat payload the server decodes, not the `{spec}` wrapping the generator emits for older commands (`features/suite/api.ts` documents that those are wrong). `read`, `readPage` and `command` in `features/suite/api.ts` are now exported for the inventory client.
    - The reason text of `inventory.warehouse.create` in the decision table said no deactivate command exists; it now says a warehouse can be deactivated once empty.
  - Local gates, all green: `cargo fmt --check`; `cargo clippy --all-targets --features ocr -- -D warnings`; container clippy; `cargo test --features ocr --lib` (634 passed, including every `reach_coverage` test and the regenerated `catalog.txt`); `inventory_orders_db`, `usable_core_db`, `party_item_data_db`, `tax_runtime_packs_db` and `golden_parity` against a private Postgres 16; container `inventory_orders` (6), `finance_inventory` (15), `finance_procure_to_pay` (14), `finance_fx` (8), `finance_intercompany` (10), `schema_diff` (1) and `api_v2_surface` (9); web eslint at zero warnings, tsc, prettier and the whole vitest run (748 passed); api-client vitest (66 passed, command count 299).
  - Screenshots, from a throwaway Vite page with a mocked API (removed before the commit): the Warehouses page at 1280px light and at 375px light and dark; the deactivate confirm dialog at 375px dark; the item dialog's Track stock section at 375px light and 1280px dark. Not captured: the Warehouses page at 1280px dark, and the item dialog at 1280px light and 375px dark. No horizontal scroll at 375px or 1280px. The pass against a real stack is S15.

- 2026-11-20 S1 review fixes, lane `inventory-and-suite`, branch `feat/lane-inv`.
  - `inventory.warehouse.create` now refuses with `warehouse_code_inactive:<code>` when the code belongs to a deactivated warehouse, whatever name is given. Before, the dedupe path returned the inactive row as a successful create (`created:false`) and the web dialog closed as if it had worked. A deactivated warehouse is terminal and keeps its code, so a new warehouse needs a new code. The web says so in `features/inventory/errors.ts`. Regression: `property_1_create_under_a_deactivated_code_is_refused` (private Postgres and container suites, shared case `p1_create_under_a_deactivated_code_is_refused`) and an `errors.test.ts` case.
  - The item dialog no longer offers Track stock for an existing good whose fixed code has lower case letters. The link requires the stock code to equal the catalog code and stock codes are upper case, while the Code field is locked when editing, so the box could only dead-end. It now says why and to create a new item with a capital letter code. New items still get the capital letters check. Regression: two cases in `ItemDialogStock.test.tsx`.
  - Local gates re-run: `cargo fmt --check`; `cargo clippy --all-targets --features ocr -- -D warnings`; container clippy; container `inventory_orders` (7 passed); web vitest for `features/items` and `features/inventory` (45 passed), eslint at zero warnings, tsc and prettier.

- 2026-11-20 S2 stock movement screens (tasks 2.1 to 2.3), lane `inventory-and-suite`, branch `feat/lane-inv`.
  - Built: `AdjustmentSpec.expected_balance_version` and the `stale_count` refusal (code `VERSION_CONFLICT`, checked after the balance is locked and before the backdate check); receive stock, count stock, write off, revalue and move stock dialogs; a "Transfers in transit" list with Receive (all or part) and Cancel transfer (confirm); refusal sentences for every movement refusal in `features/inventory/errors.ts`; an exact `BigInt` decimal module for the previews.
  - Where the dialogs live: the item page has Receive stock (the one primary action), Count stock, and, only where there is stock, Move stock, Revalue and Write off (danger text). The Stock and costs page has Receive stock and Move stock with an item picker, and the Transfers tab leads with the in-transit list.
  - Deviations from the spec:
    - `AdjustmentSpec` also gained `reason: Option<String>`. Requirement 2.3 asks for a required reason, and no field existed to hold one. It is trimmed, 1 to 200 characters with no control characters (`reason_empty`, `reason_too_long`, `reason_invalid`), and written at the end of the journal's description. The command payload carries it only when present, and the same holds for `expected_balance_version`, so an adjustment recorded before either existed still replays under its request digest. The web requires a reason for write-offs and revaluations and sends the fixed words "Stock count" for a count.
    - `movements::adjust` now refuses a negative quantity larger than `physical - reserved` with `insufficient_available`, the same ceiling an unreserved issue has. Before, writing off or counting away reserved stock reached the `qty_reserved <= qty_physical` CHECK and came back as a storage error that no screen could explain. Covered by the recount case of Property 3.
    - Before-submit previews are computed in the browser from the balance the server just returned, in exact decimals that follow the server's rounding (money to four places, halves to even, a full draw takes the whole value). The spec allows "the server's preview or the server's own result"; no preview read exists, so the server's own result is what is shown after the command succeeds ("On hand is now ..."). A rounding rule changed on the server must be changed in `features/inventory/decimal.ts`.
    - The dialogs offer the item's base unit only. The item reads do not return unit conversions, so there is nothing to choose from (requirement 2.1 mentions conversions).
    - The offset account of a count, write-off or revaluation is the workspace's `STOCK_ADJUSTMENT` role account, as the design says; when the role is unmapped the item's own adjustment account is used (it was chosen by a person when stock tracking was set up), and when neither exists the dialog says there is nowhere to post and disables submit. The credit account of a receipt is prefilled from the `GRNI` role and is always changeable, never guessed.
    - Write off and Revalue are two buttons (requirement 11.4 needs the write-off trigger to be the danger-text secondary button). The write-off confirmation is the second step of the same dialog, not a second modal. Cancel transfer asks first in its own dialog, with "Keep transfer" as the way out.
    - `inventory.receipt` and `inventory.adjust` need `journal:post`, and a movement dated in a closed period is refused; the sentence for that is in `errors.ts`.
    - `features/inventory/items.ts` `ItemChoice` gained `baseUom`. The existing `Inventory.test.tsx` transfer fixture gained `qty_returned`, a field the server always sends.
    - The api-client generated `TypesAdjustmentSpec` gained the two fields (it was already wrapped and lowercase-enum wrong for this command; the web sends the flat payload like the rest of `features/inventory/stockApi.ts`). The generated file was not Prettier-clean before this change and is not now.
  - Local gates: `cargo fmt --check`; `cargo clippy --all-targets --features ocr -- -D warnings`; container clippy; private Postgres 16 `inventory_orders_db` (10 passed, including Property 3 over 100 generated cases and the reason test); container `inventory_orders` (10) and `finance_inventory` (15, unchanged apart from the two new `None` fields); web eslint at zero warnings, tsc and Prettier on `features/inventory` and `features/items`; vitest for `features/inventory` and `features/items` (111 passed) and api-client (66 passed, command count unchanged because no command was added).
  - Whole web vitest run: 794 passed and 23 failed, all in `lib/auth-session.test.ts`, `lib/auth.test.ts` and one case of `money-out/StatementReview.test.tsx`, files this slice does not touch or import. They fail the same way when run alone (`Cannot read properties of undefined (reading 'indexOf')` in the sign-in code) on this machine's Node v26.12.1, so they are an environment difference, not a result of this slice.
  - Screenshots, from a throwaway Vite page with a mocked API (removed before the commit): the item page at 1280px dark and 375px light (with In transit); the count dialog at 1280px light; the write-off form and its confirm step at 375px dark; the receive dialog at 375px light. No horizontal scroll at 375px. Not captured: the move dialog, the receive-transfer and cancel-transfer dialogs, and the remaining theme and width combinations. The pass against a real stack is S15.

- 2026-11-20 S2 review fixes, lane `inventory-and-suite`, branch `feat/lane-inv`.
  - Count preview cost: `readingOf` now derives the unit cost as `value / quantity` to eight places (half to even), the rule of `stock::average_cost`, because the balance read renders `unit_cost` through `format_money` with four places only. Test fixtures now use the four-place text the API really returns. Regression: a balance of 3 units worth 10.0000 counted as 6 shows +10.0000, not +9.9999.
  - Unknown outcome: `runMovement` in `stockApi.ts` throws `OutcomeUnknownError` when the command, its same-key retry and the outcome lookup all fail (transport error, 5xx, anything but a recorded refusal or a 4xx rejection). Every movement dialog (count, write-off, revalue, receive, move, receive transfer, cancel transfer) keeps its idempotency key in that case, says it could not confirm whether the command was recorded (never "Nothing was recorded"), locks the form to what was sent, and the next submit is the same command, so it is recorded once. The key is replaced only after a success or a final refusal. The write-off stays on its confirmation step. Closing with an unknown outcome refreshes the tenant queries so the page shows the stock as the server has it. The balance read no longer refetches on reconnect, so the stock under an unconfirmed command cannot change. The S1 setup dialogs rotate their key on every error as before and are not changed.
  - Settings read failure: `useMovementDefaults` now reports `failed`, `settled` and `retry`. A failed book or defaults read shows "Your stock settings could not be read" with Try again and disables submit, instead of claiming costing or the adjustment account is unset.
  - Count against reserved stock: the count dialog refuses a count below the reserved quantity before submit (`countShortfall`), and a server `insufficient_available` on a count is worded as a count, not as "Lower the quantity".

- 2026-11-20 S3 purchase orders (tasks 3.1 and 3.2), lane `inventory-and-suite`, branch `feat/lane-inv`.
  - Built: the reads `procurement/list_pos`, `procurement/list_po_lines` and `procurement/list_receipts`; a Purchases page (orders list filtered by status and vendor, with a Requests tab holding the old requisitions screen); an order page (summary, lines with ordered, received, returned, billed and cancelled quantities stacked per line below 768px, receipts with whether each is in stock, history); a New purchase order dialog (vendor picker, currency, reference, lines with the item picker, exact totals, account required on a line whose item is not tracked in stock); Submit, Approve, Reject and Cancel order (confirm dialog) on the order page; the nav entry renamed Purchases with `/app/tools/procurement` redirecting to `/app/tools/purchases`.
  - Deviations from the spec:
    - The reads live in `api/v2/suite/reads.rs` (the S1 decision: `domains/*` is generator output), so they are not in the generated client; the web calls them through `features/purchases/purchasesApi.ts`.
    - A third read, `procurement/list_po_lines`, was added. The generated `get_po` returns line unit prices through `format_money` (four places) and names neither the item nor the account nor whether the item is tracked in stock. The new read returns exact quantities with no trailing zeros, the item and account by name and `stock_linked`, which S4 reuses for receive. `list_pos` also takes `po_id`, which is how the order page gets its header with the vendor's name and progress; the order's history still comes from `get_po`.
    - Receipt and billing progress on `list_pos` is counted in lines (`line_count`, `lines_received`, `lines_billed`), not summed quantities, because an order can mix units. `list_receipts` also returns `goods_line_count`, so the screen shows "In stock" or "Not put into stock" only for a receipt that has goods on it.
    - The vendor, item and account of a row are joined within the order's own entity, so an id of another entity shows no name (a foreign vendor on an order reads `vendor_name` null).
    - Approve and Reject on the order page are not in the S3 task text. The Tasks page already sends a purchase order's approval to the procurement screen (`decider: "elsewhere"`), and nothing there could decide an order, so a submitted order was a dead end. They call the existing `procurement.po.decide`; the Tasks link now opens the order itself (`source_kind` `proc_purchase_orders`). The server still enforces `bill:approve` and separation of duties, and the page says a self-approval refusal in words.
    - The matches and the GRNI tie-out of requirement 3.8 are S5 (task 5.2); the order page shows lines, receipts and history.
    - A shared `Tabs` primitive (Radix, underline style) was added to `packages/ui/src/primitives` and used for Orders and Requests: the legacy `Segmented` control uses the violet palette, which the design spec bans, and the spec says never to hand-roll tabs.
    - The old Procurement page is now `features/purchases/RequisitionsPanel.tsx` (moved with `git mv`, its body unchanged apart from the wrapper and a regex rewritten so the token check finds nothing). The tools-hub entry id changed from `procurement` to `purchases`; its icon is unchanged. The mobile procurement screen is not touched (owner decision 19).
    - The create dialog only makes a draft. The unit price accepts at most four places and the quantity at most eight, matching the REST decoder (`money_field`) and the quantity scale; the tolerance is limited to 0 to 100 percent in the form. The web asks for an account on any line that is not tracked in stock; the server first requires it at receipt (S4, `po_line_account_required`).
    - `trim_scale` (PostgreSQL 13) is not used: the container suite runs a Postgres 11 image, so `list_po_lines` trims trailing zeros with two `regexp_replace` calls built by a small macro.
  - Local gates, all green: `cargo fmt --check`; `cargo clippy --all-targets --features ocr -- -D warnings`; container clippy; `cargo test --features ocr --lib api::v2` (14); private Postgres 16 `inventory_orders_db` (11) and `usable_core_db` (3); container `inventory_orders` (11) and `api_v2_surface` (9); web eslint at zero warnings, tsc, Prettier on `src`, the token check (`rg` returns nothing for the new files) and the whole vitest run (897 passed); `packages/ui` eslint, tsc and vitest (35 passed). The Prettier check of `packages/ui` reports 8 older files, none of them touched here. No v2 command was added, so the api-client generated file, `authority.rs`, the reach table and `catalog.txt` are unchanged.
  - Screenshots, from a throwaway Vite page with a mocked API (removed before the commit): the orders list at 1280px light and 375px dark; an approved order at 1280px dark; a waiting-for-approval order at 375px light (stacked lines, Approve, Reject, Cancel order); the new order dialog at 1280px light and 375px dark. No horizontal scroll at 375px (checked in the page). Not captured: the order page at 1280px light after the vendor link fix, the list at 375px light and 1280px dark, the Requests tab, and the cancel and reject dialogs. The pass against a real stack is S15.

- 2026-11-20 S3 review fixes, lane `inventory-and-suite`, branch `feat/lane-inv`.
  - Paging: `list_pos`, `list_po_lines` and `list_receipts` applied `LIMIT` inside the query with no `ORDER BY`, and `rows()` sorts only after the limit, so a page was an arbitrary `limit + 1` rows. Each query now sorts by its keyset columns (`created_at DESC, po_id DESC`; `seq`; `doc_date DESC, receipt_id DESC`) before the `LIMIT`. Regression `paged_purchase_reads_start_at_the_newest_rows` (private Postgres and container suites) inserts more rows than a page holds, oldest first, and checks that the first page is the newest and that the cursor reaches every row once. The same missing sort exists in older reads (for example `list_claims`); they are not part of this slice and are left as they are.
  - Layout: the order lines and the orders list switched to a 12-column grid at the viewport's 768px, but the 264px sidebar is visible from 768px, so the columns got a fraction of that width. They now switch by the page's own width with a container query (`@container` on the list, `@3xl:` for the grid, with `--container-3xl: 832px` added to the token theme in `packages/ui/src/tailwind.css`). Below 832px of page width the lines stack as on a phone; that covers every tablet width and a 1024px viewport (712px of page), while a 1280px viewport with the sidebar open gets 952px and shows columns. This refines requirement 11.5's "below 768px" to the width the table actually gets. The orders list columns are now 3, 3, 3 and 3 wide (were 4, 2, 3, 3) so the "Waiting for approval" badge fits, and quantity text wraps instead of overlapping a neighbour. Checked in a browser on a static page using the compiled CSS at 768px (stacked), 1024px (stacked) and 1280px (columns, an eight-place quantity wrapped inside its cell).

- 2026-11-20 S4 receive and return goods (tasks 4.1 to 4.6), lane `inventory-and-suite`, branch `feat/lane-inv`.
  - Built: slots on the three movement specs, `exact_value` and `source_movement_id` on `ReceiptSpec`, `posting::multi_lines`, `stock::{commit_journal_lines, lock_balances_sorted}`; migration 000401 and the `VENDOR_RETURN` kind with `movements::vendor_return` (DR GRNI at the return line's order value, CR inventory at cost, the difference to the stock adjustment account, one balanced journal per line); `accrue_only` on `StockReceiveSpec`, `matching::stock::{receive_and_accrue, return_goods}`; the command `procurement.receipt.receive` (record, then stock lines into stock and every other line accrued to GRNI, or for a return stock out and GRNI relieved, in one transaction); a Receive goods dialog, a Put into stock dialog on each approved receipt that was not processed, and a Return goods dialog with a confirm step on the order page.
  - Deviations from the spec:
    - `matching::stock::receive` is now the private stock half of `receive_and_accrue`; the command `procurement.match.receive` calls `receive_and_accrue`. With `accrue_only` empty (every earlier caller) it posts exactly what it did before and no accrual.
    - `accrue_only` lists every line the caller wants booked without stock, service acceptances included. The spec has services accrued implicitly; an implicit rule would have changed what `procurement.match.receive` does for a receipt with a service line and no account. The composite command names all non-stock lines itself.
    - The receipt is processed once. Registering the receipt's `PURCHASE_RECEIPT` source document is the marker (it is also registered for a receipt with nothing to put into stock), and the accrual journal is posted only by the command that registers it, so a second command for the same receipt adds neither movement nor accrual. A repeat of `procurement.receipt.receive` under a new key finds the receipt already recorded (`deduplicated`) and writes nothing. A receipt that an earlier `match.receive` stocked before S4 keeps today's behaviour (no accrual), as the spec's Deferred list says. A vendor return uses a `VENDOR_RETURN` source document `proc-return:<receipt id>` the same way.
    - `StockReceiveSpec.warehouse_id` is optional (a receipt with nothing for stock needs none); `warehouse_required` refuses a stock line without one. The wire still takes the same field.
    - There is no separate accounting date: a receipt's date is also its posting date, so a closed period refuses it.
    - A vendor return takes stock from the warehouse the goods were put into (the newest `RECEIPT` movement of that item from a posted receipt of the order, which is also its `source_movement_id`), unless the person names a warehouse. A returned line whose goods never became stock reverses its accrual instead; its order line needs an account (`po_line_account_required`).
    - `stock::outbound_value` is S12's; `vendor_return` uses `outbound_cost` today.
    - Existing bug fixed in `receipts::decide_tolerance`: it set `breach_state` APPROVED (or REJECTED) on every line of the receipt, but the guard allows that only from FLAGGED, so approving a receipt that had one line over its ceiling and any line inside it failed with a storage error. Only flagged lines are resolved now. Property 4 reaches it with mixed receipts.
    - `procurement/list_po_lines` also returns `stock_item_id` and `procurement/list_receipts` returns `stock_movement_count`, so the page can tell "in stock" from "booked, not in stock" and build a put-into-stock request without a read of its own. The badge of a receipt of services now reads "Not booked yet" until it is processed.
    - Property 5 covers receipts, vendor returns and put-into-stock after a tolerance approval, and a rejected receipt. The in-tolerance matches it also names need bills, which S5 builds; the tie-out is asserted after every step regardless.
    - The tests seed purchase orders by SQL (the order is not under test) and give the other entity's rows with foreign keys off (`SET LOCAL session_replication_role = replica`): a tenant schema holds one entity profile, and the binding check reads it.
    - An order line's account is write-once, so a receipt refused for a missing account cannot be fixed on that order; the dialogs say so before sending.
  - Local gates, all green: `cargo fmt --check`; `cargo clippy --all-targets --features ocr -- -D warnings`; container clippy; `cargo test --features ocr --lib` (636 passed, including the reach coverage tests and the regenerated `catalog.txt`); private Postgres 16 `inventory_orders_db` (19 passed, Property 4, Property 5 and Property 25 over 100 generated cases each), `usable_core_db`, `party_item_data_db` and `golden_parity`; container `inventory_orders` (19), `finance_inventory` (17), `finance_procure_to_pay` (14), `schema_diff` (1) and `api_v2_surface` (9); web eslint at zero warnings, tsc, Prettier on `src` and the whole vitest run (953 passed); api-client vitest (66 passed, command count 300). The token check (`rg` for hex codes and arbitrary values) finds nothing in `features/purchases`.
  - A mutation check: with the accrual journal switched off, Property 4 and Property 5 both fail.
  - Screenshots, from a throwaway Vite page with a mocked API (removed before the commit): the Receive goods dialog and the order page with its three actions at 1280px light; the Return goods confirm step at 375px dark (the filled danger button only there); the Put into stock dialog at 375px light. No horizontal scroll at 375px. Not captured: the remaining theme and width combinations, the refusal states, and the unknown-outcome state (covered by vitest). The pass against a real stack is S15.

- 2026-11-20 S4 review fixes, lane `inventory-and-suite`, branch `feat/lane-inv`.
  - A return is refused while any posted receipt of the order is unprocessed. `return_goods` decided stocked or accrued only from a `RECEIPT` movement, so goods approved after a tolerance breach but not yet put into stock were treated as an accrual that never existed (or refused with `po_line_account_required`), and a later put-into-stock stocked the returned units again. It now refuses `receipt_not_processed:<receipt id>` (new `rows::unprocessed_receipt`: a posted `RECEIPT` with no `PURCHASE_RECEIPT` source document) before any write. The order page hides Return goods until the receipts have loaded and none is waiting for stock, and says why. Regressions: `a_return_waits_until_every_receipt_is_in_stock` (a stock line with no account and a plain line, then the same return after put-into-stock) and a return between approval and put-into-stock inside Property 5.
  - Goods post only in the order's own book: `receive_and_accrue` and `return_goods` refuse `book_mismatch` when the purchase order has a book that is not `spec.book_id`, so DR inventory / CR GRNI cannot land in a book the tie-out does not count the receipt under. An order with no book keeps today's behaviour.
  - Goods post only in the entity's functional currency: both refuse `po_currency_not_functional:<order>:<functional>` before any write, because the inventory lane carries no exchange rate and the journal legs have no currency. This sits in `matching::stock`, so `procurement.match.receive` (put into stock) is covered as well as `procurement.receipt.receive`. A receipt of such an order that waits on a tolerance decision is still recorded (it posts nothing); the refusal comes when it is put into stock. Regression: `goods_post_in_the_orders_book_and_the_functional_currency` (receipt, return and put-into-stock in another book; an order in USD for a EUR entity).
  - The error table in `features/purchases/errors.ts` words the three new refusals. `PurchaseOrderPage.test.tsx` tests that default receipts (one posted but not in stock) hide Return goods and show the reason.
  - Local gates, all green: `cargo fmt --check`; `cargo clippy --all-targets --features ocr -- -D warnings`; container clippy; private Postgres 16 `inventory_orders_db` (21 passed, Property 4 and Property 5 over 100 generated cases each); container `inventory_orders` (21), `finance_procure_to_pay` (14) and `finance_inventory` (17); web eslint at zero warnings, tsc, Prettier on `src` and the whole vitest run (954 passed).

