# C03 — Registration requests (controller-owned surface)

Everything below lands in `controller_owned_paths`; nothing else in the lane
touches those files. The module itself compiles standalone today via the
`#[path]`-include shims (`apps/core/tests/finance_receivables_shim.rs`,
`apps/core/tests-container/tests/finance_receivables.rs`).

## 1. `apps/core/src/finance/mod.rs`

```rust
pub mod receivables;
```

(add the line alphabetically after `posting`; the module's own `mod.rs` carries
the doc-comment.)

## 2. `apps/core/migrations/tenant_template/` — register migration `000127`

Integrated as **tenant_template `000127`** (the requested `000126` was
allocated to the C02 review-fix snapshot table mid-integration; the
worker proposal's filenames keep their original numbering). Migration
package source
`docs/finance-os/proposals/C03/migrations/m20261002_000126_create_finance_ar_lifecycle_v2.{rs,sql}`
— the `.sql` is byte-identical to
`apps/core/src/finance/receivables/migrations/tenant.sql` (which
`finance::receivables::ddl::TENANT_DDL` `include_str!`s). DDL is idempotent
(DO-block enums, `IF NOT EXISTS`); no `CREATE INDEX CONCURRENTLY`; six
`BEFORE UPDATE` guard triggers follow the C02 `commercial_document_guard`
conventions.

## 3. `apps/core/src/finance/commercial/documents/issue.rs` — the ISSUE hook

The open item (INVOICE) / credit settlement source (CREDIT_NOTE) materializes
inside `issue_document` — same transaction as `mark_issued` + the issue journal,
so issuance is atomic and a rolled-back issue leaves no half-state (FIN-005).

Inside `issue_document`, after `rows::mark_issued(...)` (and after the journal
block — `header.journal_id`/`snapshot_digest`/`document_number` are set on the
struct by then), add:

```rust
if crate::finance::receivables::materializes(kind) {
    let refreshed = rows::get_header(tx, &entity_id, &header.header_id)
        .await?
        .expect("issued header must exist");
    crate::finance::receivables::on_document_issued(tx, &inv.context, &inv, &refreshed)
        .await
        .map_err(DocumentError::from)?;
}
```

Notes:
- The hook needs the *post-issue* header (journal_id, document_number,
  snapshot_digest, accounting_date populated) — hence the refresh (or set those
  fields on the in-memory `header` before calling, either is fine).
- `DocumentError: From<ReceivableError>` is already provided on the C03 side
  (`finance/receivables/error.rs` impl `From<ReceivableError> for DocumentError` —
  actually that impl lives in `error.rs` of receivables; controller may instead
  map with `map_err(|e| DocumentError::internal(e.to_string()))` if the orphan
  rule gets in the way — the impl is legal because both types are in the same
  crate).
- Until this hook lands, `receivables.open_item.materialize` converges the
  identical rows idempotently — the hook is the atomicity upgrade, not a
  behavior change.
- If a different hook shape is preferred (e.g., a `CommercialHookRegistry`),
  `on_document_issued` is the stable entry point to call.

## 4. REST/router surface (optional for v1)

Command type vocabulary for the controller's dispatch table:

| `command_type` | capability | posting scope |
|---|---|---|
| `receivables.open_item.materialize` | `invoice:issue` | — |
| `receivables.allocation.apply` | `payment:record` (RECEIPT) / `invoice:correct` (CREDIT_NOTE) | — |
| `receivables.allocation.reverse` | `payment:reconcile` | book + date |
| `receivables.open_item.write_off` | `journal:adjust` | book + date |
| `receivables.open_item.dispute` | `payment:record` | — |
| `receivables.open_item.resolve_dispute` | `payment:record` | — |
| `receivables.open_item.promise` | `payment:record` | — |
| `receivables.open_item.close` | `payment:record` | — |
| `receivables.quote.convert` | `invoice:draft` | — |

Reads (`finance::receivables::service::get_open_item`,
`get_open_item_by_header`, `list_open_items`, `get_settlement`) gate on
`party:read`.

## 5. C02 void-path coordination (advisory, no code in this PR)

`allocation.apply` now takes the credit header `FOR UPDATE` and requires
`ISSUED`, so a voided credit can never back *new* allocations. The
complementary direction is controller-owned: `void_document` does not touch
`ar_settlement_sources`/`ar_allocation_events`, so a credit voided *after*
consuming allocations leaves those allocations standing. A coordinated void
hook (reverse the credit's allocations, then terminalize its settlement)
belongs to the C02 correction path — flagged here so the integration review
can decide where that call lands.
