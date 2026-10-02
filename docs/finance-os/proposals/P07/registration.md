# P07 registration — shared-surface needs

Worker lane `kernel` / resource `posting-kernel`. This lane touched ONLY its
allowed paths (`apps/core/src/finance/posting/*`,
`apps/core/tests-container/tests/finance_posting.rs`,
`docs/finance-os/proposals/P07/*`); the items below are the shared-surface
hooks the controller applies at integration.

## 1. Module wiring (controller-owned)

`apps/core/src/finance/mod.rs` — add one line (alphabetical, after
`identity`):

```rust
pub mod posting;
```

(`pub mod finance;` in `apps/core/src/lib.rs` already exists from the
P03–P06 integrations — no lib.rs change needed.)

Until that line lands, `finance::posting` is not part of `core_lib`'s
public API. The container suite
(`tests-container/tests/finance_posting.rs`) `#[path]`-includes
`src/finance/posting/mod.rs` (whose own `pub mod bridge;` etc. resolve
relative to the real directory) plus the nine `finance/commands` leaf
files, and declares crate-path shims
(`mod db/errors/ledger/render` glob re-exports + `mod
finance{commands,context,authorization}` re-exporting `core_lib` items),
so `crate::` references inside the module resolve to the identical
concrete types the post-wiring build sees — the tested bytes are the
same.

> Verification note: the worker additionally compiled the module inside
> `core_lib` by applying this one-line wiring locally (uncommitted) —
> `cargo check` + `cargo clippy -D warnings` clean. Evidence in
> `evidence.md` covers the `#[path]`-driven container suite that runs on
> the PR branch as committed.

## 2. Tenant migration (controller-owned allocation)

Proposed migration:
`docs/finance-os/proposals/P07/migrations/m2026MMDD_0000ALLOCATE_create_posting_tables.{rs,sql}`
— the `.sql` is byte-identical to
`apps/core/src/finance/posting/migrations/tenant.sql` (also `include_str!`'d
by `posting::ddl::TENANT_DDL`, which is what the container suite executes).

Controller steps:

1. Allocate the next tenant_template revision id (`migrations.json`
   `next_unallocated` ≈ `000117` at branch time — verify, don't assume).
2. Rename both files to `m<date>_<id>_create_posting_tables.{rs,sql}`
   under `apps/core/migrations/tenant_template/src/`; update the
   `include_str!` filename to match.
3. Register `mod m<...>;` + the `Migration` impl in
   `tenant_template/src/lib.rs` (controller-owned) and bump
   `docs/finance-os/migrations.json` head + `baseline.json` tenant head.

Creates, in the tenant schema (names unqualified — `search_path` scoped,
all idempotent, no `uuid-ossp` calls):

- `book_heads` — PK `book_id → books`, `head BIGINT`, `last_journal_id`,
  `updated_at`. One row per book; the row's own lock is the terminal
  serialization point of the posting lock order.
- `book_journals` — PK `id` (the deterministic `journal:0` effect
  derivation), FKs `book_id → books`, `entity_id → legal_entity_profile`,
  `fiscal_period_id → fiscal_periods`; `head_seq` (commit-ordered per-book
  number), `accounting_date`, `description`, `source_event_id` (the legacy
  `events` row), `command_id` (bare UUID lineage to `command_receipts` —
  no FK, receipts are terminal facts), `reversal_of` NULL; UNIQUE
  `(book_id, head_seq)` + date/event/command indexes.
- `book_journal_lines` — PK `id` (deterministic `journal-line:{ordinal}`
  derivations — no generated default), FKs `journal_id → book_journals`,
  `book_id → books`, `account_id → chart_of_accounts`, `dimension_set_id`
  NULL `→ dimension_sets`; `ordinal`, `account_number` (VARCHAR(31)),
  `accounting_date`, transaction debit/credit + currency, functional
  debit/credit + functional currency, `tax_snapshot` JSONB,
  `source_event_id`, `posted_at`; UNIQUE `(journal_id, ordinal)` +
  account/book/event indexes; CHECK non-negative, never both-sides.

No catalog-side migration is proposed.

## 3. API surface — what the entrypoints call

One posting entrypoint; the domain handler runs inside `uow::execute`'s
transaction per §6:

```rust
posting::post_journal(&registry, &ctx, journal_input).await
// -> Result<uow::Execution, CommandError>
```

- `posting::JournalPosting` — the caller-facing input:
  `book_id: Uuid`, `accounting_date: AccountingDate`,
  `description: String`, `lines: Vec<PostingLine>`
  (`account_number`, `debit`, `credit`, `currency: Option<String>`,
  `dimension_set_id: Option<Uuid>`, `tax: Option<serde_json::Value>`).
  `.to_payload(book_id)` renders the §6 envelope payload.
- `posting::post_journal(registry, ctx, input)` — resolves the book,
  builds the `CommandEnvelope` (`operation = "journal.post"`,
  `posting = Some(PostingScope { accounting_date, book_ids: [book_id] })`,
  correlation/causation inherited from the resolved context), and runs the
  bridge through `uow::execute`. Returns `Execution::{Committed, Replay}`
  — replay returns the stored receipt + effects verbatim.
- `posting::journal_identity(&command_id) -> Uuid` — the deterministic
  journal id for a command id, derivable without reads (recovery/projection
  lanes).
- Read surfaces for reporting lanes: `posting::rows::{get_journal,
  journal_lines, book_head, event_id_for_execution}` and row types
  `{BookJournal, BookJournalLine, BookHead}`.
- `posting::ddl::TENANT_DDL` — the idempotent tenant DDL (canonical SQL).
- Consts: `JOURNAL_POST`, `LEDGER_EVENT_KIND`, `BOOK_JOURNAL_KIND`,
  `LEDGER_EVENT_EFFECT_KEY`, `BOOK_JOURNAL_EFFECT_KEY`.

Handler contract (what `bridge::run` does inside the UoW): envelope op
gate → posting scope present, `effective_book`, `scope.book_ids ==
[book_id]` → `context::get_book` (missing → NOT_FOUND, entity mismatch →
FORBIDDEN, non-Active → RETRYABLE_CONFLICT `book_not_active`) →
`period_guard_for` (FOR SHARE, inside the UoW's documented order) +
semantic Open evaluation (no covering period → `period_closed`, non-Open
→ `ContextError::period_not_open` → PERIOD_CLOSED) → `get_entity_profile`
→ `plan::decode` (bounds: ≤500 lines, description ≤2000, account_number
≤31; rejects unbalanced, negative, two-sided, non-functional-currency
postings) → `resolve_accounts` (missing → NOT_FOUND `chart_of_accounts`,
inactive → FORBIDDEN `account_inactive:{n}`) → `verify_dimension_sets` →
sorted aggregate pre-locks (profile stamp, accounts) →
`ledger::command::commit` (the native path — same `BOOK_JOURNAL_ENTRY`
command type, `aggregate_id = journal:0` identity, `execution_id =
ledger-event:0` identity) → `advance_book_head` (terminal lock) →
`insert_journal` + `insert_journal_line` → `uow::succeeded` with
`BusinessId`s `{kind: BOOK_JOURNAL, key: journal_id}`, `{kind:
LEDGER_EVENT, key: event_id}` and effects `journal:0`, `ledger-event:0`,
`journal-line:{n}`.

Error surface: every failure is `CommandError` with a §5 vocabulary code —
no new codes minted. `PostingError` maps `DbErr` → DEPENDENCY_UNAVAILABLE
(`storage`), `ContextError` → its own code, `ValueError` → `vocab_code()`.

## 4. Dependencies

No `Cargo.toml` edits anywhere. The module uses only what `core_lib`
already has: `sea-orm`, `serde_json`, `uuid`, `chrono`, `sha2` (via
`commands::digest`).

## 5. Compatibility notes

- The bridge posts through `ledger::command::commit` — the legacy
  projections (`journal_entries`, `projected_ledger_entries`,
  `chart_of_accounts` balances, `tax_postings`, `events`) stay
  byte-identical; the parity test diffs normalized rows between a
  kernel-posted command and an equivalent direct `ledger::commit`.
- `command_id` on `book_journals` is a bare UUID (lineage, not a FK) —
  same choice P06 made for `command_audit_events.command_id`.
- `head_seq` is advanced under the `book_heads` row lock as the terminal
  step — a rolled-back post consumes no number (§6.6); `UNIQUE
  (book_id, head_seq)` is the backstop.
- `post_journal` needs no new envelope shape: it reuses §6's
  `posting: PostingScope` (`book_ids`, `accounting_date`) — the
  scope's `effective_book` and the plan's `book_id` must agree (mismatch
  → FORBIDDEN before any write).
- E01 FX: `functional_debit`/`functional_credit` equal the transaction
  amounts today (`plan::decode` rejects non-functional currencies with
  FEATURE_UNAVAILABLE `rate_required`); the columns are already on the
  rows so E01 needs no re-migration.
