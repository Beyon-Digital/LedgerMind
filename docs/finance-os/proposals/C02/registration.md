# C02 registration — shared-surface needs

Worker lane `commercial` / resource `commercial-document-kernel`. This
lane touched ONLY its allowed paths
(`apps/core/src/finance/commercial/documents/*`,
`apps/core/tests/finance_document_math.rs`,
`apps/core/tests-container/tests/finance_documents.rs`,
`docs/finance-os/proposals/C02/*`); the items below are the
shared-surface hooks the controller applies at integration.

## 1. Module wiring (controller-owned)

`apps/core/src/finance/commercial/mod.rs` — add one line (alphabetical,
before `master_data`):

```rust
pub mod documents;
```

Current file content is `pub mod master_data;` — `documents` sorts
before it. No other wiring: the module is self-contained, exports its
types/service fns through `documents::mod`'s `pub use`, and declares no
registrations outside itself.

Until that line lands, `finance::commercial::documents` is not part of
`core_lib`'s public API. Both test suites `#[path]`-include the module
(`tests/finance_document_math.rs` includes `calc.rs`+`error.rs` leaf
files; `tests-container/tests/finance_documents.rs` includes the module
`mod.rs` whole so `super::` references resolve exactly as they do under
`finance::commercial::documents`) behind crate-path shims (`mod db`,
`mod errors`, `mod render`, `mod tax`,
`mod finance { context, authorization, commands, posting, jobs,
evidence, workflow, identity, commercial::master_data }` re-exporting
`core_lib` items). The tested bytes are identical to the post-wiring
build.

**Serde-free constraint:** the module deliberately uses no `serde`
derives — JSON payloads/echoes are hand-encoded via
`serde_json::json!`; tax components are decoded through
`serde_json::from_str`/`from_value` only.

## 2. Tenant migration (controller-owned allocation)

Proposed migration:
`docs/finance-os/proposals/C02/migrations/m2026MMDD_0000ALLOCATE_create_commercial_documents_v2.{rs,sql}`
— the `.sql` is byte-identical to
`apps/core/src/finance/commercial/documents/migrations/tenant.sql`
(also `include_str!`'d by `documents::ddl::TENANT_DDL`, which is what
the container suite executes).

Controller steps:

1. Allocate the next tenant_template revision id (`next free: 000123`
   per dispatch — verify, don't assume). No global_catalog migration is
   needed (no changes to `global_catalog`; `next free: 000005` stays
   free).
2. Rename both files to `m<date>_<id>_create_commercial_documents_v2.{rs,sql}`
   under `apps/core/migrations/tenant_template/src/`; update the
   `include_str!` filename to match.
3. Register `mod m<...>;` + the `Migration` impl in
   `tenant_template/src/lib.rs` (controller-owned) and bump
   `docs/finance-os/migrations.json` head + `baseline.json` tenant head.

Creates, in the tenant schema (names unqualified — `search_path`
scoped):

- `commercial_document_series` — numbering series per
  `(entity_id, document_kind, code)` (UNIQUE): prefix, fiscal profile
  (`CONTINUOUS`/`PER_FISCAL_YEAR`), numbering scope
  (`STRICT`/`SEQUENTIAL`/`RELAXED`), `next_number_start`,
  `requires_approval`, `is_active`, `row_version`;
- `commercial_series_counters` — the transactional counter rows, one
  per `(entity_id, document_kind, series_id, fiscal_year_key)`; the
  allocation UPDATE locks this row inside the issuing tx (see §3).
  `commercial_counter_guard()` makes the row write-once-delete-never:
  `next_number` may only move forward;
- `commercial_headers_v2` — the document header: `document_kind`
  (`INVOICE`/`BILL`/`QUOTE`/`CREDIT_NOTE`/`DEBIT_NOTE`) + `status`
  (`DRAFT`/`ISSUED`/`VOID`) separate axes; typed columns for party,
  book, numbering facts (`series_id`, `document_number`,
  `temporary_ref`, `fiscal_year_key`, `sequence_number`), dates
  (`accounting_date`, `issue_date`, `due_date`), `currency`,
  `payment_terms_id`, doc-discount inputs (mutually exclusive,
  range-checked), correction facts (`original_header_id`,
  `independent_credit_reason`, write-once `corrected_by_header_id`),
  snapshot facts (`calc_version`, `policy_version`,
  `snapshot_digest`, `snapshot_object_key`, `evidence_id`), issue/void
  stamps, `journal_id`/`void_journal_id`, frozen totals
  (`extended/discount/net/tax/gross/rounding_residual`), memo,
  `source_channel`, `detail` JSONB (metadata only — never the only
  store of a monetary fact);
  `commercial_header_guard()` enforces the DRAFT→ISSUED→VOID
  transitions in DDL (drafts discardable; issue requires the full
  fact set + `journal_id` for posting kinds; issued facts never
  edited in place — the only permitted post-issue writes are the
  void stamps + write-once `corrected_by_header_id`);
- `commercial_lines_v2` — typed line facts: `ordinal` (stable
  identity for residual/tax attribution), `catalog_item_id`,
  explicit `account_id`, `quantity`/`unit_price` s8,
  `discount_percent` s6, computed columns
  (`extended`, `line_discount`, `doc_discount_share`, `tax_base`,
  `net_amount`, `tax_amount`, `gross_amount`), `tax_code`/`tax_mode`,
  `uom_code`, `source_line_ref`, `dimension_set_id`, `detail` JSONB;
  `commercial_line_guard()` allows free writes while the parent
  header is DRAFT and none after ISSUE (lines are restated through
  the issue path's own UPDATE);
- `commercial_line_taxes` — per-(line, component) tax facts:
  `component_name`, `rate`, `account_number` (chart account resolved
  from the component spec, or `TAX_PAYABLE`/`TAX_RECEIVABLE` role
  when the spec has none), `tax_amount`, `direction`
  (`OUTPUT`/`INPUT`), `account_id`; insert-only while DRAFT,
  frozen at issue (`commercial_line_tax_guard()`);
- `commercial_document_schedules` — the due schedule, written at
  issue (one row per issued posting doc — installments are a later
  package); `state` (`OPEN`/`PARTIALLY_SETTLED`/`SETTLED`/`WAIVED`),
  early-discount pair from payment terms;
  `commercial_schedule_guard()` keeps `due_date`/`amount` write-once;
- `commercial_document_credits` — credit/debit-note → original link
  facts; `UNIQUE(credit_header_id, target_header_id)`, `applied_amount`
  starts 0 (application is the allocation lane's job), `reason`;
- `commercial_document_payments` — allocation pointer rows per
  header (`applied_total` write-once-increasing); created empty by
  this package (payments lane consumes);
- `commercial_document_fulfillments` — the delivery axis:
  `state` (`NOT_STARTED`/`PARTIAL`/`FULFILLED`/`CANCELLED`),
  `quantity_ordered`/`quantity_fulfilled`; guarded transitions,
  terminal `FULFILLED`/`CANCELLED`
  (`commercial_fulfillment_guard()`).

## 3. Lock-order + transaction notes (normative)

- The service declares `envelope.posting = Some(PostingScope)`
  on issue/void/correct/cancel_replace commands whenever the document
  carries a book — the UoW then takes `period_guard_for(…, FOR SHARE)`
  BEFORE the handler's business locks (contract
  `lock-order-and-transactions.md`). Handlers never take period guards
  themselves.
- Number allocation is `INSERT … ON CONFLICT DO NOTHING` +
  `UPDATE … RETURNING` on the counter row — the row lock is held to
  commit, serializing concurrent issuers on the same series; a failed
  issue rolls back and releases the number (proved by the container
  race + failed-issue tests). No `MAX(number)+1`, no PG sequences —
  gaps happen only through voids.
- `mark_void` carries `corrected_by_header_id` so cancel-replace
  stamps the pointer in the same single UPDATE the guard allows.

## 4. API surface registration (note for the perimeter lane)

Command operations this package exposes (capability in brackets):

- `commercial.document_series.upsert` — `policy:manage`
- `commercial.document.draft` / `.update` / `.discard` —
  `invoice:draft` (receivable) / `bill:draft` (payable)
- `commercial.document.issue` — `invoice:issue` / `bill:post`
- `commercial.document.void` / `.correct` / `.cancel_replace` —
  `invoice:correct` / `bill:approve`
- `commercial.document.fulfill` — draft capability of the side

See `contract-impact.md` for the naming/capability decisions that need
contract-level ratification.
