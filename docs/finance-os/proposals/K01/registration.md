# K01 registration — shared-surface needs

Worker lane `banking` / resource `banking-import`. This lane touched
ONLY its allowed paths (`apps/core/src/finance/banking/*`,
`apps/core/tests-container/tests/finance_bank_import.rs`,
`docs/finance-os/proposals/K01/*`); the items below are the
shared-surface hooks the controller applies at integration.

## 1. Module wiring (controller-owned)

`apps/core/src/finance/mod.rs` — add one line (alphabetical, before
`commands`):

```rust
pub mod banking;
```

Current file content is
`pub mod authorization|commands|commercial|context|evidence|identity|jobs|migration|posting|workflow;`
— `banking` sorts first.

(`pub mod finance;` in `apps/core/src/lib.rs` already exists — no
lib.rs change needed.)

Until that line lands, `finance::banking` is not part of `core_lib`'s
public API. The container suite
(`tests-container/tests/finance_bank_import.rs`) `#[path]`-includes the
module's leaf files and declares crate-path shims (`mod db`, `mod
errors`, `mod finance { context, authorization, commands, jobs,
evidence, workflow, commercial::master_data }` re-exporting `core_lib`
items), so `crate::`/`super::` references inside the module resolve to
the identical concrete types the post-wiring build sees — the tested
bytes are the same.

**Serde-free constraint:** like P08–P11/C01, the module deliberately
uses no `serde` derives — `tests-container` has `serde_json` but not
`serde` in its `[dependencies]` (controller-owned). All JSON
payloads/receipts are hand-encoded via `serde_json::json!`.

## 2. Tenant migration (controller-owned allocation)

Proposed migration:
`docs/finance-os/proposals/K01/migrations/m2026MMDD_0000ALLOCATE_create_banking_tables.{rs,sql}`
— the `.sql` is byte-identical to
`apps/core/src/finance/banking/migrations/tenant.sql` (also
`include_str!`'d by `banking::ddl::TENANT_DDL`, which is what the
container suite executes).

Controller steps:

1. Allocate the next tenant_template revision id (`next free: 000123`
   per dispatch — verify, don't assume). No global_catalog migration is
   needed (`next free: 000005` stays free).
2. Rename both files to `m<date>_<id>_create_banking_tables.{rs,sql}`
   under `apps/core/migrations/tenant_template/src/`; update the
   `include_str!` filename to match.
3. Register `mod m<...>;` + the `Migration` impl in
   `tenant_template/src/lib.rs` (controller-owned) and bump
   `docs/finance-os/migrations.json` head + `baseline.json` tenant
   head.

Creates, in the tenant schema (names unqualified — `search_path`
scoped):

- `bank_accounts` — one row per declared bank account, entity-scoped;
  `account_key` is the stable caller identity
  (`UNIQUE(entity_id, account_key)`); optional `party_id REFERENCES
  parties` ties the account to a C01 counterparty; only
  `external_ref_masked` is stored (§19.2 — raw account numbers never
  land in this schema); `connector IN (CSV|OFX|QFX|MANUAL)`,
  `posting_role IN (LEDGER|CLEARING)` names the account's later
  posting role explicitly; `banking_account_guard()` freezes identity
  columns (entity/key/opened_*), forbids DELETE, and permits a
  one-way ACTIVE → CLOSED transition plus display/institution/role
  edits; CLOSED never reopens.
- `bank_imports` — one row per `(entity_id, bank_account_id,
  source_sha256)` — the UNIQUE is the linearization point making
  re-import of the same source resolve to the SAME import; keeps the
  raw source bytes (`content BYTEA`, ≤4MiB), the pinned parser
  (`parser_name` + `parser_version`), the caller-declared `mapping`,
  the parser's `assumptions`, the `unmapped_fields` list, per-status
  `stats`, and `evidence_id` → the evidence object recorded at stage
  time; `banking_import_guard()` freezes identity columns
  (entity/account/sha/content/parser/mapping) — a later lifecycle
  update may only move status/stats/assumptions/commands.
- `bank_import_rows` — the staged row set, `UNIQUE(import_id,
  row_index)` claim per source row; each row carries the
  content-derived `source_row_key` (sha256, see §4), the matchable
  `line_fingerprint` (booking_date + amount + currency + direction),
  normalized fields, the bounded `raw` capture (≤16KiB JSONB, else
  `{"truncated":true,...}`), and `status IN (PARSED, MALFORMED,
  COMMITTED, DUPLICATE)`; `banking_staged_row_guard()` freezes
  identity columns (import/row_index/source_row_key/raw) and forbids
  DELETE — a malformed row's raw content and `parse_error` stay
  visible forever.
- `bank_statement_lines` — committed lines, one per staged row that
  passed parse; the `UNIQUE(entity_id, source_row_key)` claim is what
  dedupes re-imports across files; `line_fingerprint` +
  `idx_bank_statement_lines_fingerprint` index the ambiguity
  grouping; `ambiguous BOOLEAN` marks lines awaiting human
  adjudication; `recon_status` starts `QUEUED` — matching/posting is
  K02/K03's job and this lane writes nothing else;
  `banking_line_guard()` freezes every committed field and forbids
  DELETE — a line may only gain `ambiguous = TRUE` (adjudication
  flips it back through the same guarded UPDATE path) plus
  `row_version + 1`.

All DDL is idempotent (`IF NOT EXISTS` everywhere; `CREATE OR REPLACE
FUNCTION` + `DROP TRIGGER IF EXISTS` for the guards); no `CREATE INDEX
CONCURRENTLY` inside the transactional applier (§18.3).

### Guard design note (§3 semantics)

No guard is bypassed anywhere; each table's own trigger also enforces
`row_version = OLD + 1` (the `banking_row_guard()` /
`banking_append_only()` helpers are declared alongside for K02+
surfaces and are not attached to any K01 trigger):

- `banking_account_guard()` (`bank_accounts` BEFORE UPDATE OR
  DELETE): DELETE always raises; UPDATE freezes identity columns
  (id/entity/key/currency/external_ref/connector/opened_*) and
  forbids reopen (`OLD.status = 'CLOSED'` → `NEW.status` must stay
  'CLOSED') — a closed account may still take display edits, never a
  second life.
- `banking_import_guard()` (`bank_imports` BEFORE UPDATE OR DELETE):
  DELETE always raises; UPDATE must keep entity/account/kind/sha/
  content/parser/mapping/staged_* identical — provenance is
  immutable once staged.
- `banking_staged_row_guard()` (`bank_import_rows` BEFORE UPDATE OR
  DELETE): DELETE always raises; UPDATE freezes
  id/import/entity/row_index/source_row_key/raw — a staged row's
  content may only gain commit bookkeeping (status/bank_line_id).
- `banking_line_guard()` (`bank_statement_lines` BEFORE UPDATE OR
  DELETE): DELETE always raises; UPDATE freezes every committed
  field except `ambiguous`, `recon_status`, `row_version`,
  `updated_at` — and `ambiguous` is one-way (TRUE may never be
  cleared by UPDATE; adjudication is a K02 concern, e.g. a new
  adjudication row/command rather than a flag flip).

## 3. Capability & vocabulary dependencies (none new)

- `capability::BANK_IMPORT` (`"bank:import"`) already exists in
  `finance::authorization` (P04) — every banking op gates on it
  inside the command handler (`uow::execute` does not
  capability-check; the lane does).
- All error codes come from the frozen 17-code vocabulary in
  `finance::context::error` — no new codes requested. Reasons are
  scoped strings like `capability:bank:import`,
  `import_not_parsed`, `account_closed`, `mapping.not_object`,
  `parsed_row_incomplete`.
- Currency validation goes through `CurrencyCode::parse` (P04) —
  unsupported codes yield `FEATURE_UNAVAILABLE`, never silent
  acceptance. Amounts stay `NUMERIC(28,4)` (numeric params/text
  casts — no float anywhere).

## 4. Command surface (for the controller's API notes)

Five operations through `uow::execute`, all entity-scoped
(`book_id = None` — an import belongs to the entity's account, not a
book), plus one job-handler entry point:

| op | command_type | effects |
|---|---|---|
| `open_bank_account` | `banking.account.open` | `bank_account.opened` |
| `update_bank_account` | `banking.account.update` | `bank_account.updated` |
| `stage_import` | `banking.import.stage` | `bank_import.staged` + `evidence_object.recorded` + `job.enqueued` |
| `parse_import` | `banking.import.parse` | `bank_import.parsed` + `bank_import_row.staged` (per row) + `work_item.created` (per malformed row / unmapped-fields batch) |
| `commit_import` | `banking.import.commit` | `bank_statement_line.committed` (per new line) + `work_item.created` (per ambiguity group) + `bank_import.committed` |

Job runner: `run_imports_once(registry, ctx, &ClaimSpec)` claims
leased jobs on handler `banking.import.process` (enqueued by
`stage_import`, dedupe key `banking-import:{import_id}`) and drives
each through `parse_import` → `commit_import` as two separate
`uow::execute` commands (no epochs — separate receipts), then
`queue::complete`/`queue::fail` (`RETRYABLE` iff the failure code is
`RETRYABLE_CONFLICT`, else `Permanent`). Job input is
`{"import_id": "<uuid>"}` only — content never transits the queue.

**Import ≠ posting:** `commit_import` writes
`bank_statement_lines` (`recon_status = 'QUEUED'`) and nothing else —
no `book_journals`, no ledger tables, no posting ops. A suite test
asserts `book_journals` stays empty after a full drive.

No API-surface wiring requested — callers are later packages (K02
reconciliation, statement feeds). Nothing in `api/mod.rs`,
`ledger/command.rs`, `ledger/projections.rs`, `db/routing.rs`,
api-client, or CI is touched.

## 5. WorkItem / workflow surface used (no edits)

The lane emits to, but does not modify, P10 surfaces:

- `workitem::create` on `queue = 'banking'`, actions
  `["acknowledge","resolve","escalate"]`:
  - `bank.import.row_malformed` — dedupe
    `bank-malformed:{import_id}:{row_index}`, `source_version = 1`,
    `safe_parameters` carries `import_id`, `row_index`,
    `parse_error`, `raw_preview` (≤512 chars).
  - `bank.import.unmapped_fields` — dedupe
    `bank-unmapped:{import_id}`, `source_version = 1`,
    `safe_parameters` carries `import_id` + the full
    `unmapped_fields` list.
  - `bank.line.ambiguous` — dedupe
    `bank-ambiguous:{bank_account_id}:{line_fingerprint}`,
    `source_version = <group size>` (a second colliding import bumps
    the version and reopens the same item),
    `safe_parameters` carries `import_id`, `bank_account_id`,
    `line_fingerprint`, `line_ids` (the whole colliding group).

## 6. Dedup / idempotency stack (normative §12.1)

Four independent claim points, each a `UNIQUE` +
`ON CONFLICT DO NOTHING RETURNING`:

1. Import claim: `bank_imports(entity_id, bank_account_id,
   source_sha256)` — same source bytes re-staged under a different
   command key resolves to the same import; material inequality
   (different parser/mapping/kind for identical bytes) denies
   `IDEMPOTENCY_CONFLICT`.
2. Staged-row claim: `bank_import_rows(import_id, row_index)` —
   re-parse of the same import re-claims in place (idempotent).
3. Line claim: `bank_statement_lines(entity_id, source_row_key)` —
   the content-derived `sha256` of
   `entity:account:provider:{provider_ref}` (provider-referenced rows
   dedupe ACROSS files) or
   `entity:account:file:{source_sha256}:{row_index}` (anonymous rows
   dedupe within the file). A re-import of the same source or a
   second file containing the same provider reference claims the
   same key — never a second line.
4. Ambiguity grouping: `line_fingerprint` =
   `sha256(entity:account:fp:{booking_date}:{amount}:{currency}:{direction})`.
   When a new line's fingerprint collides with an existing line the
   whole group is flagged `ambiguous = TRUE` and a deduped WorkItem
   lists every colliding `bank_line_id` — equal-value rows are
   preserved and surfaced, never silently dropped or auto-merged.
