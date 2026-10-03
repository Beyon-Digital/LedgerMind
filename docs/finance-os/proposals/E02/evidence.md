# E02 — Evidence

Real-Postgres proofs in
`apps/core/tests-container/tests/finance_multibook.rs` (testcontainers,
`postgres:11-alpine`; the byte-identical `books::ddl::TENANT_DDL`
proposed as migration `m20261003_0000ALLOCATE_create_finance_books`).
Commands run through the real `uow::execute` — envelopes, idempotency
keys, `SET LOCAL search_path`, capability gates — and every balance /
provenance assertion reads raw SQL on `book_journals`,
`book_journal_lines`, `book_effect_sources`, `book_initializations`,
`book_treatment_maps`, `events`, `chart_of_accounts`, and
`projected_ledger_entries`.

The fixture boots the full kernel (P04 context + P07 posting + E01 fx +
P06 commands + P10 workflow) and layers the books DDL on top; the
module's own bytes run via `#[path]`-include, identical to the
post-wiring build.

| Proof | What it shows |
|---|---|
| `batch_posts_all_books_atomically` | §14.2 headline: one `books.batch.post` on source `INV-*` projects into three books in ONE command transaction — PRIMARY `MIRROR` (USD, `100.0000`), SECONDARY `MIRROR` (EUR, `90.0000` at the bound feed `0.9000`), SECONDARY `REMAP` (USD, `1200→9000` / `4000→9100`). Each book balances independently (`Σfunctional_debit = Σfunctional_credit` per `book_id`), exactly one `book_journals` row per book, `book_effect_sources` binds all three journals to `source_kind/source_id`, the map id + version `1`, and the EUR leg carries `rate_version_id` + `rate_id`. |
| `secondary_journals_never_pollute_legacy` | The primary leg lands in `chart_of_accounts.current_balance` (`1000: +500.0000`, `4000: −500.0000`) and `projected_ledger_entries` (exactly 2 rows) while the secondary journal only lands a `SECONDARY_BOOK_JOURNAL_ENTRY` event — event-type counts are `1` and `1`. Legacy read surface = PRIMARY only. |
| `secondary_only_adjustment_is_isolated` | `books.adjustment.post` (`7.5000` expense leg) writes a second journal on the SECONDARY book only — primary journal count stays `1`, chart balances unchanged, the book still balances (`57.5000`). |
| `batch_failure_rolls_back_everything` | With the secondary's covering period `CLOSED`, the batch fails `PERIOD_CLOSED` and **nothing** survives: `book_journals` 0 on both books, both `events` types 0, chart untouched, no `book_effect_sources` row — the multi-book commit is one transaction. |
| `initialize_uses_declared_opening` | `books.initialize` on a DRAFT SECONDARY book bound to an `APPROVED` approval (`bound_digest` over the exact declared payload — procedure `DECLARED_OPENING` v1 + `manifest://reviewed-tb-2026-06` + opening lines + `approval_id`) posts the declared opening journal (`DR 1000:90 / CR 6000:90` in the book's EUR), writes `book_initializations` (procedure + version + manifest digest + approval + journal + command), and activates the book — inside one transaction. The primary never gains a journal (no balance copy anywhere). |
| `initialize_denied_without_bound_approval` | No such approval → `FORBIDDEN approval_ref_invalid`; an approval still `REQUESTED` (undecided) bound to this intent → `APPROVAL_REQUIRED approval_pending`; the book stays `DRAFT`. |
| `draft_book_and_draft_map_are_denied` | Unactivated map: no-active resolution → `FORBIDDEN no_active_treatment_map`; pinning the DRAFT map → `FORBIDDEN`. Once activated, a DRAFT book's leg → `FORBIDDEN book_not_active`. |
| `replay_binds_the_same_rows` | Same idempotency key + identical payload → `Execution::Replay` with the original `command_id`; journal counts and the secondary event count stay at `1`. |
| `map_activation_supersedes_prior_version` | Activating v2 retires v1 to `RETIRED` in the same transaction (one-ACTIVE partial unique); a later batch's `book_effect_sources` rows all bind `map_id = v2`, `version = 2`. |
| `conversion_without_rate_is_denied` | A USD→EUR leg with no stored feed fails `RATE_REQUIRED` — zero journals on either book (no 1:1 fallback anywhere). |
| `adjust_leg_uses_book_lines` | An `ADJUST` rule builds its journal from the request's `adjustment_lines[book]` (already book-currency) — the book carries `3.2500`, not the source `80.0000`; the chart sees none of it. |
| `cross_entity_book_writes_are_denied` | A map rule targeting another entity's book → `FORBIDDEN rule_book_scope` at create; `books.adjustment.post` on the foreign book → `FORBIDDEN`. |
| `adjustment_gate_requires_active_secondary` | `DRAFT` secondary → `FORBIDDEN book_not_active`; the PRIMARY book → `FORBIDDEN adjustment_primary_book` (secondary-only adjustments only). |

## Negative invariants asserted

- **Atomicity**: every denial above rolls the whole command — journal,
  event, effect-source, map, and initialization writes are verified at
  zero rows after each failure path.
- **Balanced independently**: per-book `Σdebits = Σcredits` asserted on
  every committed book after every commit (identity legs, converted
  legs, `ADJUST` legs, the opening journal).
- **Provenance**: `book_effect_sources` rows always carry
  `journal_id + book_id + source_kind/source_id + map/version +
  command_id`; converted legs additionally bind `rate_version_id` +
  `rate_id` — append-only enforced by `books_append_only()` triggers.
- **No source cloning**: the batch posts journal projections into
  `book_journals` only; nothing re-creates a source document — the only
  writes are journals, lines, the leg event, and the provenance link.
- **No unreviewed copies**: `books.initialize` requires a bound
  `APPROVED` approval over the exact declared payload (digest drift →
  `FORBIDDEN`); the opening journal is the declaration, never a read of
  primary balances.
- **Lock ordering**: accounts are collected across all plans first,
  then taken in ONE sorted `FOR UPDATE` pass (`ORDER BY id`) before any
  journal write; `period_guard_for` FOR SHARE precedes the handler —
  the P07 ordering contract holds.
- **Monetary_String**: every amount travels `format_money` /
  `NUMERIC(28,4)` — conversions use `Money::convert` HALF_EVEN with the
  per-side residual landing deterministically on the largest converted
  line.

## Suite results (2026-10-03, `devin/e02-secondary-books`)

- `cd apps/core && CARGO_INCREMENTAL=0 cargo test` — **195 passed /
  0 failed / 0 ignored** (the lane isn't wired into `mod.rs` until the
  controller registers it — this run proves the rest of the tree
  unchanged).
- `docker info` — Docker present; `SKIP_DOCKER_TESTS` unset — nothing
  skipped.
- `CARGO_INCREMENTAL=0 cargo test --manifest-path
  tests-container/Cargo.toml` (full suite, all test binaries) —
  **379 passed / 0 failed / 0 ignored**; `finance_multibook` alone
  **13 passed / 0 failed / 0 ignored**.
- `CARGO_INCREMENTAL=0 cargo clippy --all-targets -- -D warnings`
  (apps/core) — clean.
- `CARGO_INCREMENTAL=0 cargo clippy --manifest-path
  tests-container/Cargo.toml --all-targets -- -D warnings` — clean.
- `rustfmt --check` on the books subtree + the test file — clean.
  (`cargo fmt --check` on the whole tests-container crate trips on a
  pre-existing import-ordering diff in `finance_agent_grounding.rs`
  landed by A01 on the integration branch — outside this lane's
  allowed paths; flagged, not touched.)

## Known boundaries (registration.md)

- `SECONDARY_BOOK_JOURNAL_ENTRY` is recorded-but-unprojected by design
  (registration §4) — any later read-model for secondary books is a new
  projection decision, not a change to `ledger/command.rs` from this
  lane.
- `books.batch.post` resolves the map inside the command (pinned map id
  or latest ACTIVE); pre-read `batch_scope_books` only sizes
  `PostingScope.book_ids` — it never writes.
- Book lifecycle beyond DRAFT→ACTIVE (`ARCHIVED`) is declared in the
  CHECK but has no transition command in this lane — a later lifecycle
  lane owns it.
- `legal_entity_profile.functional_currency` stays the PRIMARY book's
  anchor; SECONDARY `books.currency` is the profile override.
