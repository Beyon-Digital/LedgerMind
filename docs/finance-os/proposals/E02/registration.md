# E02 — Registration requests (controller-owned surface)

Everything below lands in `controller_owned_paths`; nothing else in the
lane touches those files. The module compiles standalone today via the
`#[path]`-include shim inside
`apps/core/tests-container/tests/finance_multibook.rs` — identical bytes
to the post-wiring build (`super::` resolves under `books`, `crate::`
through the test's shim tree).

## 1. `apps/core/src/finance/mod.rs`

```rust
pub mod books;
```

(add the line alphabetically between `banking` and `commands`;
`finance/books/mod.rs` carries its own doc-comment.)

## 2. `apps/core/migrations/tenant_template/` — allocate + register

Request: **tenant_template `000135`** (head after E01's merged `000134`).
Migration package
`docs/finance-os/proposals/E02/migrations/m20261003_0000ALLOCATE_create_finance_books.{rs,sql}`
— rename `0000ALLOCATE` → the allocated revision, register the `mod` +
`Box::new(...)` lines next to the E01 `m20261003_000134` entries in
`apps/core/migrations/tenant_template/src/lib.rs`. The `.sql` is
byte-identical to `apps/core/src/finance/books/migrations/tenant.sql`
(`include_str!`ed as `finance::books::ddl::TENANT_DDL`) and was applied
verbatim inside the container proofs.

DDL is idempotent (`CREATE TABLE IF NOT EXISTS`, `CREATE UNIQUE INDEX IF
NOT EXISTS`, `CREATE OR REPLACE FUNCTION`, `DROP TRIGGER IF EXISTS` +
`CREATE TRIGGER`, `ADD COLUMN IF NOT EXISTS`); VARCHAR+CHECK vocab — no
new enum types, no `CREATE INDEX CONCURRENTLY`.

- `books` gains `currency VARCHAR(3)` + `policy_version VARCHAR(64)`
  (both nullable; PRIMARY rows backfilled `currency = entity functional`,
  `policy_version = 'v1'` — the PRIMARY path never reads either column,
  SECONDARY carries the profile).
- `book_treatment_maps` — `(entity_id, source_kind, version)` unique;
  partial unique `book_treatment_maps_one_active` (one ACTIVE map per
  `(entity_id, source_kind)`); `status DRAFT|ACTIVE|RETIRED`.
- `book_treatment_rules` — per-map `(book_id, ordinal)` treatment spec
  (`MIRROR|REMAP|ADJUST` + `account_map` jsonb).
- `book_effect_sources` — append-only provenance:
  `journal_id → {book, source_kind/source_id, treatment_map(+version),
  rule, rate_version_id/rate_id, command_id}`.
- `book_initializations` — append-only declaration:
  `book_id unique → {procedure(+version), source_ref, manifest_digest,
  approval_id, journal_id (nullable), command_id}`.
- `books_append_only()` — `BEFORE UPDATE OR DELETE` deny on
  `book_treatment_rules`, `book_effect_sources`,
  `book_initializations`; `BEFORE DELETE` on `book_treatment_maps`.
- `books_map_guard()` — `book_treatment_maps`: `row_version` +1 CAS,
  frozen natural key `(entity_id, source_kind, version)`, lifecycle
  edges `DRAFT→ACTIVE|RETIRED`, `ACTIVE→RETIRED` only.

No `global_catalog` migration — all six commands reuse existing
capabilities (see §3); the controller's `000005` slot stays unused.

## 3. Command dispatch table

| `command_type` | handler (`books::service`) | capability | posting scope | `CommandTarget` |
|---|---|---|---|---|
| `books.secondary.create` | `create_secondary_book` | `entity:manage` | — | — |
| `books.map.create` | `create_treatment_map` | `policy:manage` | — | — |
| `books.map.activate` | `activate_treatment_map` | `policy:manage` | — | `book_treatment_maps/{map_id}` + `expected_version` |
| `books.batch.post` | `post_batch` | `journal:post` | date + **all map-rule books** (pre-resolved by `batch_scope_books`) | — |
| `books.adjustment.post` | `post_adjustment` | `journal:adjust` | date + the adjusted book | — |
| `books.initialize` | `initialize_book` | `policy:manage` | date + the new book | `books/{book_id}` + approval binding |

Command-name constants live at `finance::books::types::command`
(`SECONDARY_CREATE`, `MAP_CREATE`, `MAP_ACTIVATE`, `BATCH_POST`,
`ADJUSTMENT_POST`, `INITIALIZE`, plus the internal op label
`SECONDARY_LEG`). `contract_version` = `types::CONTRACT_V1` (`1`).

`books.batch.post` needs a `PostingScope.book_ids` covering every book
in the resolved map — the service pre-reads the map + rules on a
read-only tenant pass (`batch_scope_books`) to size the envelope; the
handler re-resolves everything authoritatively inside the UoW
transaction. No shared-surface edit needed: `PostingScope` already takes
a book list and `period_guard_for` FOR SHARE-locks every period row it
covers.

## 4. Secondary journal events — no projection dispatch

Secondary legs commit through `ledger::command::commit` with
`command_type = SECONDARY_BOOK_JOURNAL_ENTRY`
(`finance::books::types::SECONDARY_BOOK_JOURNAL_ENTRY` =
`"SECONDARY_BOOK_JOURNAL_ENTRY"`, 27 chars — fits
`events.event_type VARCHAR(63)`; the column is free-form, no CHECK).

`ledger/command.rs` dispatches projections by exact match on
`BOOK_JOURNAL_ENTRY` / `ACCOUNT_UPSERT`; the secondary type is
**recorded-but-unprojected** — truth lands in `events` (execution-id
dedupe included) while `chart_of_accounts.current_balance`,
`projected_ledger_entries`, and `tax_postings` never see it. That is the
acceptance "a legacy v1/GraphQL request still returns PRIMARY results
only" — proven at the row level in `finance_multibook.rs`
(`secondary_journals_never_pollute_legacy`). **No `command.rs` edit is
requested** — the design intentionally avoids the projection dispatch.

## 5. Effect kinds staged by the module (uow `NewEffect.effect_kind`)

`LEDGER_EVENT`, `BOOK_JOURNAL` (shared vocab, reused), plus new string
vocab `BOOK_EFFECT_SOURCE`, `BOOK`, `TREATMENT_MAP`,
`BOOK_INITIALIZATION` — published per command as business ids + effect
rows; no new outbox machinery (`effect_kind` is VARCHAR, no CHECK).
`finance::books::types::effect_kind` holds the constants.

## 6. Legacy read paths — unchanged

`chart_of_accounts`, `projected_ledger_entries`, `journal_entries`,
`tax_postings`, trial-balance/income-statement/balance-sheet readers —
no edits requested anywhere. Secondary balances live only in
`book_journals`/`book_journal_lines` keyed by `book_id` and join to
source truth through `book_effect_sources`; a future reporting lane can
expose per-book trial balances over the same tables.

## 7. Migration ids requested

| target | id | file |
|---|---|---|
| `tenant_template` | `000135` | `migrations/m20261003_0000ALLOCATE_create_finance_books.{rs,sql}` |
| `global_catalog` | — | none needed |
