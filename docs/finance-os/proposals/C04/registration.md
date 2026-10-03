# C04 — Registration requests (controller-owned surface)

Everything below lands in `controller_owned_paths`; nothing else in the lane
touches those files. The module compiles standalone today via the
`#[path]`-include shim inside
`apps/core/tests-container/tests/finance_payables.rs` — identical bytes to the
post-wiring build (`super::` resolves under `payables`, `crate::` through the
test's shim tree).

## 1. `apps/core/src/finance/mod.rs`

```rust
pub mod payables;
```

(add the line alphabetically between `migration` and `posting`; the module's
own `mod.rs` carries the doc-comment.)

## 2. `apps/core/migrations/tenant_template/` — register migration `000128`

Allocate id **tenant_template `000128`**. Migration package
`docs/finance-os/proposals/C04/migrations/m20261002_000128_create_finance_ap_lifecycle_v2.{rs,sql}`
— the `.sql` is byte-identical to
`apps/core/src/finance/payables/migrations/tenant.sql` (which
`finance::payables::ddl::TENANT_DDL` `include_str!`s). DDL is idempotent
(`IF NOT EXISTS` everywhere, `CREATE OR REPLACE FUNCTION`, `DROP TRIGGER IF
EXISTS` + `CREATE TRIGGER`); VARCHAR+CHECK vocab, no new enum types, no
`CREATE INDEX CONCURRENTLY`; five `BEFORE UPDATE`/`DELETE` guard triggers
follow the C02 `commercial_document_guard` conventions (transition matrices +
frozen origin columns + write-once post stamps + append-only event spines).

In `apps/core/migrations/tenant_template/src/lib.rs` add, next to the C03
`m20261002_000127_create_finance_ar_lifecycle_v2` registration:

```rust
mod m20261002_000128_create_finance_ap_lifecycle_v2;
// inside Migrator::migrations():
Box::new(m20261002_000128_create_finance_ap_lifecycle_v2::Migration),
```

No `global_catalog` migration is needed — the lane ships no global-catalog
DDL.

## 3. `apps/core/src/finance/commercial/documents/issue.rs` — the ISSUE hook

The payable open item (BILL) / debit-note settlement source (DEBIT_NOTE)
materializes inside `issue_document` — same transaction as `mark_issued` +
the issue journal, so issuance is atomic and a rolled-back issue leaves no
half-state (FIN-005). Mirror the existing C03 receivables block:

```rust
// 13. AP materialization — payable open item / debit-note source.
if crate::finance::payables::materializes(header.kind) {
    let refreshed = rows::get_header(tx, &entity_id, &header.header_id)
        .await?
        .expect("issued header must exist");
    crate::finance::payables::on_document_issued(tx, ctx, inv, &refreshed)
        .await
        .map_err(DocumentError::from)?;
}
```

Notes:
- `payables::materializes(kind)` returns true for `Bill` and `DebitNote`
  only — receivables keeps its own kinds; the two hooks are disjoint.
- `DocumentError: From<PayableError>` is **already provided on the C04
  side** — the impl lives in `apps/core/src/finance/payables/error.rs`
  (orphan-legal: the local `PayableError` sits inside the trait's params),
  so no controller edit in `documents/error.rs` is needed; `.map_err
  (DocumentError::from)` resolves once the module is wired.
- Until this hook lands, `payables.bill.post` materializes through the same
  `materialize_header` path idempotently — the hook is the atomicity
  upgrade, not a behavior change.
- If a different hook shape is preferred (e.g., a `CommercialHookRegistry`),
  `on_document_issued` is the stable entry point to call.

## 4. `apps/core/tests-container/tests/schema_diff.rs` — fold-in table list

Append the six AP tables to the `extra_tables` expected vec (they sort
before `approval_steps` — `ap_` precedes `app`):

```rust
"ap_allocation_events",
"ap_bill_events",
"ap_bills",
"ap_open_item_events",
"ap_open_items",
"ap_settlement_sources",
```

## 5. REST/router surface (optional for v1)

Command-type vocabulary for the controller's dispatch table:

| `command_type` | capability | posting scope |
|---|---|---|
| `payables.bill.register` | `bill:draft` | — |
| `payables.bill.submit` | `bill:draft` | — |
| `payables.bill.decide` | `bill:approve` | — |
| `payables.bill.post` | `bill:post` | book + accounting date |
| `payables.bill.cancel` | `bill:draft` | — |
| `payables.bill.resolve_duplicate` | `bill:draft` | — |
| `payables.open_item.materialize` | `bill:post` | — |
| `payables.allocation.apply` | `payment:record` | — |
| `payables.allocation.reverse` | `payment:reconcile` | book + accounting date |
| `payables.open_item.write_off` | `journal:adjust` | book + accounting date |
| `payables.open_item.hold` / `release_hold` | `payment:prepare` | — |
| `payables.open_item.close` | `payment:record` | — |

Reads (`finance::payables::service::get_bill`, `list_bills`, `get_open_item`,
`get_open_item_by_header`, `list_open_items`, `get_settlement`,
`vendor_statement`) gate on `party:read`.

## 6. Optional shim test (mirrors C03)

If the controller wants the compile-under-shim guard C03 has, add
`apps/core/tests/finance_payables_shim.rs` copying
`tests/finance_receivables_shim.rs` with the shim mapped to
`core_lib::finance::payables` and an assertion like
`TENANT_DDL.contains("ap_open_items")`. Not required — the container suite
already `#[path]`-includes the module byte-identically.
