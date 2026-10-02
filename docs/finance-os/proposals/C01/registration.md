# C01 registration — shared-surface needs

Worker lane `commercial` / resource `commercial-master-data`. This lane
touched ONLY its allowed paths
(`apps/core/src/finance/commercial/master_data/*`, its parent
`apps/core/src/finance/commercial/mod.rs`,
`apps/core/tests-container/tests/finance_parties.rs`,
`docs/finance-os/proposals/C01/*`); the items below are the
shared-surface hooks the controller applies at integration.

## 1. Module wiring (controller-owned)

`apps/core/src/finance/mod.rs` — add one line (alphabetical, between
`commands` and `context`):

```rust
pub mod commercial;
```

Current file content is
`pub mod authorization|commands|context|evidence|identity|jobs|migration|posting|workflow;`
— `commercial` sorts between `commands` and `context`.

The lane itself created the new file
`apps/core/src/finance/commercial/mod.rs` (an allowed parent path) — its
whole content today is:

```rust
pub mod master_data;
```

Later commercial packages (documents, invoicing) will add siblings here.

(`pub mod finance;` in `apps/core/src/lib.rs` already exists — no lib.rs
change needed.)

Until that line lands, `finance::commercial::master_data` is not part of
`core_lib`'s public API. The container suite
(`tests-container/tests/finance_parties.rs`) `#[path]`-includes the
module's leaf files and declares crate-path shims (`mod db`, `mod
errors`, `mod finance { context, authorization, commands, jobs,
evidence, workflow }` re-exporting `core_lib` items plus `#[path] mod
wfdigest` for `workflow::digest::bound` internals the
beneficiary-approval test needs), so `crate::`/`super::` references
inside the module resolve to the identical concrete types the
post-wiring build sees — the tested bytes are the same.

**Serde-free constraint:** like P08–P11, the module deliberately uses no
`serde` derives — `tests-container` has `serde_json` but not `serde` in
its `[dependencies]` (controller-owned). All JSON payloads/receipts are
hand-encoded via `serde_json::json!`.

## 2. Tenant migration (controller-owned allocation)

Proposed migration:
`docs/finance-os/proposals/C01/migrations/m2026MMDD_0000ALLOCATE_create_master_data_tables.{rs,sql}`
— the `.sql` is byte-identical to
`apps/core/src/finance/commercial/master_data/migrations/tenant.sql`
(also `include_str!`'d by
`commercial::master_data::ddl::TENANT_DDL`, which is what the container
suite executes).

Controller steps:

1. Allocate the next tenant_template revision id (`next free: 000122`
   per dispatch — verify, don't assume). No global_catalog migration is
   needed (no changes to `global_catalog`; `next free: 000005` stays
   free).
2. Rename both files to `m<date>_<id>_create_master_data_tables.{rs,sql}`
   under `apps/core/migrations/tenant_template/src/`; update the
   `include_str!` filename to match.
3. Register `mod m<...>;` + the `Migration` impl in
   `tenant_template/src/lib.rs` (controller-owned) and bump
   `docs/finance-os/migrations.json` head + `baseline.json` tenant head.

Creates, in the tenant schema (names unqualified — `search_path`
scoped):

- `parties` — one row per real-world counterparty; `external_ref` is
  `UNIQUE(entity_id, external_ref)` when present (adopt-or-conflict
  import key); `row_version` optimistic-concurrency column guarded by
  `commercial_row_guard()`;
- `party_roles` — role windows (`CUSTOMER`/`VENDOR`/`PAYEE`) per
  party; partial
  unique `idx_party_roles_live` enforces one live row per
  `(party_id, role)`; `commercial_role_guard()` freezes all identity
  columns (party/role/opened_*) and permits the only legal transition —
  a live row gaining `closed_at`/`closed_command_id` (no reopen, no
  delete — see §3 note);
- `party_addresses`, `party_tax_identities`,
  `party_contact_channels` — append-friendly detail rows per party;
- `payment_terms` — reusable terms (due_days, optional early-discount
  pair, `UNIQUE(entity_id, code)`);
- `beneficiary_details` — restricted bank/account profiles per party
  (`UNIQUE(party_id, label)` — one party may hold several restricted
  instruments); holds only `account_display` (masked) + `secret_ref`
  (opaque vault/token reference — raw bank detail never lands in this
  schema) + `detail_hash` (SHA-256 binding of the stored detail set);
  `commercial_beneficiary_guard()` freezes
  identity columns, forbids DELETE, and enforces
  `current_revision = OLD+1` / `row_version = OLD+1` — the pointer may
  only move forward one step, matching exactly the appended
  `beneficiary_revisions` row;
- `beneficiary_revisions` — append-only revision chain
  (`UNIQUE(beneficiary_id, revision)` starting at 1);
  `commercial_append_only()` trigger blocks UPDATE/DELETE;
- `units_of_measure` — `UNIQUE(entity_id, code)` catalog of UoMs;
- `catalog_items` — goods/services master (`UNIQUE(entity_id, sku)`),
  links to `payment_terms`/`units_of_measure` by id;
- `prices` — item price points per currency/uom (buy/sell side,
  `UNIQUE(item_id, currency, uom_id, side)`);
- `account_role_mappings` — explicit `account_role →
  chart_of_accounts.id` per `book_id` (FK) with optional `currency`
  overlay — `UNIQUE(book_id, account_role, currency)` plus a partial
  unique making `currency IS NULL` the all-currencies default
  (Postgres <15 lacks NULLS NOT DISTINCT); `account_role` CHECK limits
  to the 10-role vocabulary (`AR_CONTROL`, `AP_CONTROL`,
  `CUSTOMER_ADVANCE`, `VENDOR_ADVANCE`, `REVENUE_DEFAULT`,
  `EXPENSE_DEFAULT`, `TAX_PAYABLE`, `TAX_RECEIVABLE`, `BANK_FEES`,
  `SUSPENSE`); this is THE substitute for account-name heuristics;
- `legacy_contact_map` — append-only `contact_id → party_id` binding
  (`PRIMARY KEY(legacy_contact_id)` deterministic claim, the P11
  migration_event_map pattern; `mapped_by IN ('EXPLICIT','IMPORT')`,
  `detail JSONB`); `legacy_contact_map_append_only` trigger forbids
  UPDATE/DELETE — contact ids resolve forever.

All DDL is idempotent (`IF NOT EXISTS` everywhere; `CREATE OR REPLACE
FUNCTION` + `DROP TRIGGER IF EXISTS` for the four guards); no
`CREATE INDEX CONCURRENTLY` inside the transactional applier (§18.3).

### Guard design note (§3 semantics)

No guard is bypassed anywhere:

- `commercial_role_guard()` (`party_roles` BEFORE UPDATE OR DELETE):
  DELETE always raises; UPDATE is legal only when every identity column
  is unchanged AND the row moves live → closed
  (`OLD.closed_at IS NULL AND NEW.closed_at IS NOT NULL`). The service's
  close path (`parties::close_live_role`) issues exactly that UPDATE.
- `commercial_beneficiary_guard()` (`beneficiary_details` BEFORE UPDATE
  OR DELETE): DELETE always raises; UPDATE must step
  `current_revision` and `row_version` by exactly +1 — so the detail
  row's revision pointer is provably the head of the append-only
  `beneficiary_revisions` chain written in the same transaction.
- `commercial_append_only()` (`beneficiary_revisions`,
  `legacy_contact_map`): any UPDATE/DELETE raises — the revision chain
  and the contact→party binding are immutable forever.
- `commercial_row_guard()` (`parties` BEFORE UPDATE): enforces
  `row_version = OLD+1` and freezes `entity_id` — the row-level
  optimistic-concurrency floor under the service's
  `expected_version` check.

## 3. Capability & vocabulary dependencies (none new)

- `capability::PARTY_READ` / `capability::PARTY_WRITE` already exist in
  `finance::authorization` (P04) — used for all read/write gates;
  `EXTERNAL_AUDITOR` carries PARTY_READ only, giving the suite a
  native "read-only denial" role.
- All error codes come from the frozen 17-code vocabulary in
  `finance::context::error` — no new codes requested. Invalidation of
  pending approvals surfaces as `APPROVAL_STALE` / `beneficiary_moved`
  via `workflow::verify_binding`, never by editing approval rows.
- Currency validation goes through `CurrencyCode::parse` +
  `.metadata()` (P04) — unsupported codes yield
  `FEATURE_UNAVAILABLE`, not silent acceptance.

## 4. Command surface (for the controller's API notes)

Nine operations through `uow::execute`, all entity-scoped
(`book_id = None` — master data is entity-level, not book-level):

| op | command_type | effects |
|---|---|---|
| `create_party` | `commercial.party.create` | `party.created` (+`party.role.opened` per role) |
| `update_party` | `commercial.party.update` | `party.updated` |
| `register_beneficiary` | `commercial.beneficiary.register` | `beneficiary.registered` |
| `revise_beneficiary` | `commercial.beneficiary.revise` | `beneficiary.revision.appended` (+`approval.invalidated`, `work_item.created` per pending approval) |
| `map_contact` | `commercial.contact.map` | `contact.mapped` |
| `import_contacts` | `commercial.contacts.import` | per-contact `contact.imported` / `contact.duplicate_suspect` |
| `upsert_terms` | `commercial.terms.upsert` | `terms.upserted` |
| `upsert_catalog_item` | `commercial.catalog.upsert` | `catalog.upserted` (+`price.upserted` when price included) |
| `map_account_role` | `commercial.account_role.map` | `account_role.mapped` |

No API-surface wiring requested — callers are later packages (C02+
document issuing, payment lanes). Nothing in `api/mod.rs`,
`ledger/command.rs`, `ledger/projections.rs`, `db/routing.rs`,
api-client, or CI is touched.

## 5. WorkItem / workflow surface used (no edits)

The lane emits to, but does not modify, P10 surfaces:

- `workitem::create` — `party-duplicate:{entity}:{sha256(name)}`
  dedupe keys on `queue = 'master-data'` for suspected duplicates
  (action `review`/`dismiss`), and `payment-reapproval:{approval_id}:{revision}`
  on `queue = 'payments'` for bank-detail invalidations (action
  `review`).
- `workitem::resolve_source_items` — resolves the approver-queue items
  of each bound-but-pending payment approval when a bank-detail
  revision lands (`resolution = 'beneficiary_moved'`).
- `workflow::approval::verify_binding` — unchanged; its existing
  `beneficiary_revision` comparison is what fail-closes stale
  pending approvals at execution time.
