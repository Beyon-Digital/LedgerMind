# O02 — Registration requests (controller-owned surface)

Everything below lands in `controller_owned_paths`; nothing else in the lane
touches those files. The module compiles standalone today via the
`#[path]`-include shim inside
`apps/core/tests-container/tests/finance_procurement.rs` — identical bytes to
the post-wiring build (`super::` resolves under `procurement`, `crate::`
through the test's shim tree).

## 1. `apps/core/src/finance/mod.rs`

```rust
pub mod procurement;
```

(add the line alphabetically between `posting` and `receivables` — the
module's own `mod.rs` carries the doc-comment.)

## 2. `apps/core/migrations/tenant_template/` — register migration `000134`

Allocate id **tenant_template `000134`**. Migration package
`docs/finance-os/proposals/O02/migrations/m20261003_0000ALLOCATE_create_finance_procurement.{rs,sql}`
— the `.sql` is byte-identical to
`apps/core/src/finance/procurement/migrations/tenant.sql` (which
`finance::procurement::ddl::TENANT_DDL` `include_str!`s). DDL is idempotent
(`IF NOT EXISTS` on all 12 tables, `CREATE OR REPLACE FUNCTION`, `DROP TRIGGER
IF EXISTS` + `CREATE TRIGGER`); VARCHAR+CHECK vocab, no new enum types, no
`CREATE INDEX CONCURRENTLY`; five `BEFORE UPDATE` lifecycle-guard triggers
plus four `UPDATE OR DELETE` append-only event-spine triggers follow the C02
`commercial_document_guard` conventions.

In `apps/core/migrations/tenant_template/src/lib.rs` add, next to the K04
`m20261003_000133_create_finance_psp_connectors` registration:

```rust
mod m20261003_000134_create_finance_procurement;
// inside Migrator::migrations():
Box::new(m20261003_000134_create_finance_procurement::Migration),
```

No `global_catalog` migration is needed — the lane ships no global-catalog
DDL.

## 3. Tables owned (tenant schema)

`proc_budgets`, `proc_budget_events`, `proc_requisitions`,
`proc_requisition_lines`, `proc_requisition_events`, `proc_purchase_orders`,
`proc_po_lines`, `proc_po_events`, `proc_receipts`, `proc_receipt_lines`,
`proc_receipt_events`, `proc_link_refs`. All `proc_`-prefixed per the
`ap_*`/`ar_*` convention — no collision with any existing tenant table.

## 4. No other shared-surface needs

- No root-router / `ledger/command.rs` / `db/routing.rs` changes: every write
  goes through the existing `uow::execute` typed-command path with
  `command_name` values under `procurement.*` (see contract-impact.md).
- No api-client exports, no CI changes, no Copilot registry entries.
- The O04 (matching) lane consumes `proc_po_lines` counters +
  `proc_receipt_lines` rows read-side and calls `service::mark_po_billed` /
  `service::mark_po_paid` write-side; nothing in this lane touches
  `procurement/matching/*` (O04-owned) or C04's `ap_*` tables.
