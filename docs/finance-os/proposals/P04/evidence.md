# P04 evidence

## Coverage map (acceptance → proof)

| Acceptance | Where proven |
|---|---|
| Exactly one ACTIVE PRIMARY per entity | `books_one_active_primary` partial unique index (DDL); `ddl_constraints_hold` (raw-SQL second-active-PRIMARY rejected); `one_active_primary_concurrent_rejection` (two connections race `activate_book` — exactly one commits, loser gets `RETRYABLE_CONFLICT`; post-state COUNT = 1) |
| No overlapping periods | `create_fiscal_period` serializes on `book_calendar_guard` (atomic `INSERT … ON CONFLICT DO UPDATE … RETURNING` = create + FOR UPDATE in one statement, §5.4 fallback since EXCLUDE/btree_gist isn't assumed); `concurrent_period_overlap_rejected` (two connections race overlapping inserts — exactly one commits; half-open boundary legal) |
| No float / silent overflow / parse-to-zero | Value types hold `rust_decimal::Decimal` + `CurrencyCode` — no `f32`/`f64` in construction, arithmetic, serde, or storage. 8 proptest properties (256 cases): exact-or-typed-error for add/sub/convert/extended (construction bound `|money·rate| < 1e28 < Decimal::MAX ≈ 7.9e28` makes representable results always so); `SCALE_EXCEEDED`/`MAGNITUDE_OVERFLOW`/`MALFORMED_CURRENCY_CODE`/`DECIMAL_OVERFLOW` rejections; `parse` never coerces to zero |
| Dimension ownership + effective dates | Composite FK `(entity_id, dimension_id)` proven by raw-SQL cross-entity rejection (`ddl_constraints_hold`); `verify_member` + `create_dimension_value` entity check (`dimension_sets_membership_and_ownership`); canonical digest pure-membership property (sorted, deduped, order-insensitive) in the unit suite; period half-open interval tests (`is_within`, boundary `end_date` exclusive in `period_state_machine_and_guard`) |
| Locked error vocabulary | `error::VOCAB` = the 17 codes; `vocab_locks_the_17_codes` test asserts membership; domain errors carry `code()` ∈ VOCAB + `reason()` + `next_action()` |
| Period state machine | `transition_period`/`reopen_period` rules in `period_state_machine_and_guard`: OPEN→SOFT_CLOSED→CLOSED→LOCKED, `CLOSED→OPEN` needs operation+reason, `LOCKED` terminal, illegal jumps → `PERIOD_CLOSED`/`illegal_transition:`, `VERSION_CONFLICT` on stale `expected_version`, `closed_by_operation`/`open_operation_id`/`reopen_reason` stamped |
| Disabled-state gates | SECONDARY book → `FEATURE_UNAVAILABLE`/`SECONDARY_BOOKS_DISABLED_UNTIL_E02`; `FxRate::inverse`/conversion path stays behind `FX_DISABLED_UNTIL_E01` semantics (rate types exist; FX *operations* unimplemented by design); well-formed unconfigured currency → `FEATURE_UNAVAILABLE`/`unsupported_currency:ZZZ`; malformed → `INVALID_CURRENCY` |
| Currency immutability | `functional_currency_immutable_after_first_posting`: pre-posting change OK (version bump), `record_first_posting` (idempotent) freezes → `FEATURE_UNAVAILABLE`/`functional_currency_immutable:` |

## Suite inventory

- `apps/core/tests/finance_context_values.rs` — 25 tests: 17 unit + 8
  proptest properties (`ProptestConfig::with_cases(256)`). Unit: currency
  parse/metadata/minor-units, magnitude bounds per type, mismatch,
  conversion provenance, residual, wire serde round-trips, digest
  membership semantics, half-open dates, state machine vocab, vocabulary
  completeness.
- `apps/core/tests-container/tests/finance_context.rs` — 7 DB tests:
  `ddl_constraints_hold` (CHECK/FK/partial-unique via raw SQL),
  `provisioning_defaults_and_gates` (USD/UTC/GENERIC_SME/1 defaults +
  SECONDARY + unsupported-currency gates),
  `functional_currency_immutable_after_first_posting`,
  `one_active_primary_concurrent_rejection`,
  `concurrent_period_overlap_rejected`,
  `period_state_machine_and_guard`,
  `dimension_sets_membership_and_ownership`.

Both suites `#[path]`-include the same source bytes until `lib.rs` gets
`pub mod finance;` (see `registration.md`). The container crate lacks
`serde`/`sha2`, so it supplies a same-signature `digest` stand-in — the
canonical sha256 digest's correctness is proved in the unit suite, and the
suite executes the proposal's `.sql` verbatim (`include_str!`), so DDL and
service expectations cannot drift.

## Concurrency proofs are deterministic (no sleeps/barriers)

- Guard-row upsert holds an `xlock` on `book_calendar_guard(book_id)` — the
  loser transaction blocks at the DB until the winner commits, then sees
  the winner's period and rejects. Either interleaving satisfies the test.
- `books_one_active_primary` blocks the second committing `ACTIVE` until
  the first commits → unique violation → `RETRYABLE_CONFLICT`.

## Deviations

- `src/finance/mod.rs` created (`pub mod context;`) — technically outside
  the literal `context/*` allowlist; flagged in `registration.md` for
  controller alternative.
- `src/finance/context/error.rs::VOCAB` and `wire.rs` are added modules
  (inside allowed paths).

## Risks → controller

- `#[path]` include strategy means tests compile the module twice until
  wiring lands — no correctness risk, small compile cost.
- `FxRate < 1e4` bound is a deliberate domain choice (see
  `contract-impact.md` note 1) — contract column bound is wider.
- Construction-error vocabulary gap: `ValueError` reason tokens map to no
  single vocab code; adapter decision deferred to P05.
