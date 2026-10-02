# P07 evidence — book-aware posting, period gate, legacy projection bridge

Worker lane `kernel` / resource `posting-kernel` / branch
`devin/p07-posting` off `finance-os/integration`.

## Gates run (from `apps/core`, `CARGO_INCREMENTAL=0`, one cargo process at a time)

| Command | Result |
|---|---|
| `cargo test` (default suite) | **156 passed / 0 failed / 0 ignored** |
| `cargo test --manifest-path tests-container/Cargo.toml` | **120 passed / 0 failed / 0 ignored** — every suite incl. `schema_diff`, `reads`, `perf_bench`, all docker-backed |
| `cargo clippy --all-targets -- -D warnings` | clean (0 warnings in-workspace) |
| `cargo clippy --manifest-path tests-container/Cargo.toml --all-targets -- -D warnings` | clean (0 warnings in-workspace) |

Toolchain: rustc/cargo 1.97.1. Engine: Postgres 17 (testcontainers
`Postgres::default()` finance image; the suite also runs the
`postgres:11-alpine` legacy containers). Docker server 29.7.2 —
`docker info` OK, no suite skipped.

`tests-container` breakdown: `finance_posting` 14 (this lane),
`finance_commands` 21, `finance_authorization` 14, `copilot_runs` 27,
`finance_context` 7, `finance_identity_provisioning` 7,
`finance_identity` 5, harness `faults`/`fixtures`/`race` 3+3+3,
`replay`/`gate` 2+2, plus `commands_integration`, `contacts`,
`copilot_evals`, `copilot_integration` ×3, `db_routing`, `perf_bench`,
`reads` ×2, `schema_diff`, `vault_integration`.

## What the suite proves (all on real Postgres via the P02 harness)

`tests-container/tests/finance_posting.rs` — 10 `#[tokio::test]`
integration cases + 4 digest unit tests `#[path]`-included through the
module. Every fixture provisions a real tenant schema (pool tenant,
`CATALOG_DDL` + `context::ddl::TENANT_DDL` + `posting::ddl::TENANT_DDL`),
a primary book, a 2026 fiscal year with one covering period, and a
4-account chart (one inactive).

- **Happy path** (`post_journal_commits_event_and_both_projection_sets`):
  one command commits the legacy event row, the legacy projection rows
  (`journal_entries`, `projected_ledger_entries`, `chart_of_accounts`
  balances, `tax_postings`), AND the new book projections
  (`book_journals` + 3 `book_journal_lines` + `book_heads.head=1`) in a
  single transaction; receipt `result`/`business_ids` name the
  deterministic journal id and event id.
- **Period gate** (`period_gate_rejects_before_any_write`): period
  CLOSED (and no-covering-period) → `PERIOD_CLOSED` before any write —
  zero events, zero journal rows, zero book rows.
- **Plan validation** (`plan_validation_rejects_before_any_write`): 8
  sub-cases — empty lines, unbalanced, negative, two-sided, >500 lines,
  oversized description/account_number, non-functional currency
  (`rate_required`), book mismatch — all reject pre-write with §5 codes.
- **UoW atomicity** (`uow_rolls_back_ledger_writes_when_posting_fails`):
  a pre-seeded `book_journals` row colliding with the deterministic
  journal id fails AFTER `ledger::command::commit` wrote the event +
  projections → DEPENDENCY_UNAVAILABLE and the whole tx rolls back —
  event, projections, book rows all absent (verified by row counts).
- **Replay byte-stability** (`replay_is_byte_stable_and_writes_nothing`):
  re-posting the same `(operation, key)` returns `Execution::Replay` with
  a byte-identical receipt/effects and writes nothing — heads/events/
  journal counts unchanged; `resolve_outcome` recovery returns the same.
- **Concurrency** (`concurrent_posts_to_same_book_commit`): harness
  `RaceGate` releases 4 posters on distinct keys — all commit, heads
  serialize to 1..4 with no gaps or dupes, each journal's `head_seq`
  unique per book.
- **Lock protocol** (`posting_share_lock_blocks_close_for_update`): a
  posting mid-flight holds `FOR SHARE` period guards → a concurrent
  `transition_period` CLOSE (FOR UPDATE) blocks until the posting commits
  (bounded `pg_stat_activity` wait probe — no sleeps).
- **Legacy parity** (`legacy_bridge_projection_parity`): identical
  journal posted via `post_journal` (tenant A) vs direct
  `ledger::command::commit` (tenant B) → normalized
  `chart_of_accounts`/`projected_ledger_entries`/`tax_postings` row sets
  diff to zero; `journal_entries` match on description/value_date/line
  payloads.
- **Unknown command** (`unknown_command_type_rejects_without_projection`):
  an unmapped `command_type` through the bridge handler rejects with
  FEATURE_UNAVAILABLE `unmapped_command_type` — nothing projected.
- **Currency gate** (`first_posting_stamps_currency_gate`): the first
  post stamps `functional_currency`/`first_posted_at` on the entity
  profile; a later `set_functional_currency` attempt →
  FEATURE_UNAVAILABLE (immutability gate).

## Deviations / escalations

- **Sorted aggregate pre-locks added inside the documented tier.** The
  concurrency test caught a real deadlock: the legacy upsert locks
  `chart_of_accounts` rows in payload order while the line inserts' FK
  checks need `FOR KEY SHARE` on the same rows after the head advance —
  lane A held acct-X waiting on `book_heads`, lane B held `book_heads`
  waiting on acct-X's share lock. The bridge now takes `FOR UPDATE` on
  the account set in sorted `id` order (plus the entity profile when
  stamping `first_posted_at`) *before* `ledger::command::commit`, making
  the "sorted business aggregates" tier concrete — consistent global
  order ⇒ no cycle. Recorded in `contract-impact.md` §1.
- **`book_journal_lines.id` carries no generated default.** Tenant DDL
  runs under `SET LOCAL search_path` without `public`, so
  `uuid_generate_v4()` is unreachable there (matching the template
  migration precedent). All produced-row ids are deterministic
  `effect_identity` derivations anyway — replay-stable by construction.
- **`#[path]` include is `posting/mod.rs` at crate root**, not an inline
  `mod posting` — nested `pub mod bridge;` resolves relative to the real
  directory (the P05/P06 per-leaf pattern doesn't apply since `mod.rs`
  is itself outside `src/`'s module tree pre-wiring).

## Verification done locally, not committed

`pub mod posting;` was added to `finance/mod.rs` in a scratch checkout to
confirm the module compiles inside `core_lib` (`cargo check` + `clippy
-D warnings` clean), then reverted — the wiring line belongs to the
controller (registration.md §1).
