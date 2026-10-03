# O03 — Registration requests (controller-owned surface)

Everything below lands in `controller_owned_paths`; nothing else in the lane
touches those files. The module compiles standalone today via the
`#[path]`-include shim inside
`apps/core/tests-container/tests/finance_inventory.rs` — identical bytes to
the post-wiring build (`super::` resolves under `inventory`, `crate::`
through the test's shim tree).

## 1. `apps/core/src/finance/mod.rs`

```rust
pub mod inventory;
```

(add the line alphabetically between `integrations` and `jobs`; the
module's own `mod.rs` carries the doc-comment.)

## 2. `apps/core/migrations/tenant_template/` — allocate migration `000134`

Allocate id **tenant_template `000134`** (next free at authoring).
Migration package
`docs/finance-os/proposals/O03/migrations/m20261003_0000ALLOCATE_create_finance_inventory.{rs,sql}`
— rename `0000ALLOCATE` to `000134` in the file names AND the
`include_str!` inside the `.rs`; the `.sql` is byte-identical to
`apps/core/src/finance/inventory/migrations/tenant.sql` (which
`finance::inventory::ddl::TENANT_DDL` `include_str!`s). DDL is idempotent
(`IF NOT EXISTS` everywhere, `CREATE OR REPLACE FUNCTION`,
`DROP TRIGGER IF EXISTS` + `CREATE TRIGGER`); VARCHAR+CHECK vocab, no new
enum types, no `CREATE INDEX CONCURRENTLY`; twelve `BEFORE UPDATE`/`DELETE`
guard triggers (transition matrices + write-once identity/dispatch stamps +
monotonic counters + append-only movement/layer/reservation-event/UOM/
source-line spines). One `DEFERRABLE INITIALLY DEFERRED` FK on
`inv_stock_movements.transfer_id` resolves the transfer↔dispatch-movement
cycle inside the single command transaction.

In `apps/core/migrations/tenant_template/src/lib.rs` add, next to the K04
`m20261003_000133_create_finance_psp_connectors` registration:

```rust
mod m20261003_000134_create_finance_inventory;
// inside Migrator::migrations():
Box::new(m20261003_000134_create_finance_inventory::Migration),
```

No `global_catalog` migration is needed — the lane ships no global-catalog
DDL.

## 3. `apps/core/tests-container/tests/schema_diff.rs` — fold-in table list

Append the thirteen inventory tables to the `extra_tables` expected vec
(they sort after `"integrations"`-prefixed entries and before `"jobs"` —
`inv_` precedes `invo`/`j`):

```rust
"inv_costing_policies",
"inv_item_uom_conversions",
"inv_items",
"inv_locations",
"inv_reservation_events",
"inv_reservations",
"inv_source_document_lines",
"inv_source_documents",
"inv_stock_balances",
"inv_stock_movements",
"inv_transfers",
"inv_valuation_layers",
"inv_warehouses",
```

## 4. Command-type vocabulary for the controller's dispatch table

| `command_type` | capability | posting scope |
|---|---|---|
| `inventory.item.create` | `entity:manage` | — |
| `inventory.item.update` | `entity:manage` | — |
| `inventory.warehouse.create` | `entity:manage` | — |
| `inventory.location.create` | `entity:manage` | — |
| `inventory.costing_policy.set` | `entity:manage` | — |
| `inventory.source_document.register` | `entity:manage` | — |
| `inventory.receipt` | `journal:post` | book + accounting date |
| `inventory.issue` | `journal:post` | book + accounting date |
| `inventory.adjust` | `journal:post` | book + accounting date |
| `inventory.reserve` | `journal:adjust` | — |
| `inventory.reservation.release` | `journal:adjust` | — |
| `inventory.transfer.dispatch` | `journal:adjust` | — |
| `inventory.transfer.receive` | `journal:adjust` | — |
| `inventory.transfer.cancel` | `journal:adjust` | — |

Posting commands carry `PostingScope{accounting_date, book_ids}` on the
envelope — `uow::execute` takes the FOR SHARE period guards before the
handler runs, and the handler's first lock is the entity posting profile
(`stock::lock_profile_for_posting`, mirroring the commercial bridge), then
the stock balance row `FOR UPDATE`, then the reservation/transfer row —
aggregate → stock → account tiers, no inversions with P07's sorted account
locks inside `posting::commit_journal`.

Reads (`finance::inventory::service::get_item`, `get_balance`,
`list_balances`, `get_movement`, `list_movements`, `get_reservation`,
`list_reservations`, `get_transfer`, `list_transfers`,
`get_costing_policy`) gate on `party:read`.

## 5. Optional shim test (mirrors C03/C04)

If the controller wants the compile-under-shim guard, add
`apps/core/tests/finance_inventory_shim.rs` copying
`tests/finance_payables_shim.rs` with the shim mapped to
`core_lib::finance::inventory` and an assertion like
`TENANT_DDL.contains("inv_stock_movements")`. Not required — the
container suite already `#[path]`-includes the module byte-identically.
