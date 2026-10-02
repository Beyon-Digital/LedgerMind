# P04 registration — shared-surface needs

Worker lane `accounting-context` / resource `book-context-model`. This lane
touched ONLY its allowed paths; the items below are the shared-surface hooks
the controller applies at integration.

## 1. Module wiring (controller-owned)

`apps/core/src/lib.rs` — add:

```rust
pub mod finance;
```

`apps/core/src/finance/mod.rs` already exists in this lane (allowed path:
`apps/core/src/finance/context/*` covers the tree; `finance/mod.rs` is the
parent shim `pub mod context;` — included here for completeness; the
controller may instead create it identically).

Until that line lands, `finance` is not part of `core_lib`'s public API.
Both test suites therefore `#[path]`-include the module files directly —
this is **deliberate**: every file under `src/finance/context/` references
only `super::` siblings and external crates, never `crate::`, so the same
bytes compile inside the test binaries today and inside `core_lib` after
wiring. No include-order tricks; `cargo test` is green either way.

## 2. Tenant-template migration (controller-owned allocation)

Proposed migration: `docs/finance-os/proposals/P04/migrations/m2026MMDD_0000ALLOCATE_create_finance_context_tables.rs`
with its canonical DDL in the adjacent `.sql` (byte-identical via
`include_str!` — the container suite executes the same file).

Controller steps:

1. Allocate the next tenant revision id (`migrations.json`
   `next_unallocated` ≈ `000114` at branch time — verify, don't assume).
2. Rename both files to `m<date>_<id>_create_finance_context_tables.{rs,sql}`
   under `apps/core/migrations/tenant_template/src/`; update the
   `include_str!` filename to match.
3. Register `mod m<...>;` + the `Migration` impl in
   `tenant_template/src/lib.rs` (controller-owned) and bump
   `docs/finance-os/migrations.json` head + `baseline.json` template head.

Table set created: `legal_entity_profile`, `books` (+ partial unique index
`books_one_active_primary`), `book_calendar_guard`, `fiscal_years`,
`fiscal_periods`, `dimension_definitions`, `dimension_values`,
`dimension_sets`, `dimension_set_members`.

## 3. Dependencies

No `Cargo.toml` edits were made (forbidden). The module uses only deps
already in `apps/core/Cargo.toml`: `rust_decimal`, `sea-orm`, `sha2`,
`serde`, `serde_json` (test), `chrono`, `uuid`, `proptest` (dev), `tokio`.

**Optional** (not required for green): `tests-container/Cargo.toml` lacks
`serde` and `sha2`. The container suite works around this — `wire.rs`
(serde impls) stays core-only and the suite provides a same-signature
`digest` stand-in (FNV-1a) while the canonical sha256 digest is covered by
the unit suite. If the controller prefers the real sha256 + serde impls
inside the container crate too, add `sha2 = "0.10.9"` and
`serde = "1.0.228"` to `tests-container` deps and swap the local `mod
digest` for `#[path] digest.rs`/`wire.rs` includes. No code change needed.

## 4. API surface (for P05/P07 to consume)

- `finance::context::values` — `Money`, `CurrencyCode`, `Quantity`,
  `UnitPrice`, `FxRate`, `Percentage`, `AccountingDate`,
  `CurrencyConversion`, `RoundedAmount`, `RoundingMode`,
  `ConversionDirection`, `SUPPORTED_CURRENCIES`,
  `DEFAULT_FUNCTIONAL_CURRENCY`/`DEFAULT_ACCOUNTING_TIMEZONE`/
  `DEFAULT_PROFILE_KIND`/`DEFAULT_PROFILE_VERSION`.
- `finance::context::entity` — `create_entity_profile`,
  `get_entity_profile`, `set_functional_currency`,
  `record_first_posting` (P07 calls this inside the posting transaction).
- `finance::context::books` — `create_book`, `activate_book`,
  `provision_primary_book`, `active_primary_book`, `get_book`,
  `get_book_by_code`.
- `finance::context::calendar` — `create_fiscal_year`,
  `create_fiscal_period`, `transition_period`, `reopen_period`,
  `period_guard_for` (the FOR SHARE lock step P07 inserts between command
  receipt and business-aggregate locks), `lock_calendar_guard`.
- `finance::context::dimensions` — `create_dimension`,
  `create_dimension_value`, `ensure_dimension_set`, `set_members`,
  `verify_member`; `digest::canonical_set_digest` + `MemberSpec`.
- `finance::context::error` — `ValueError` (construction class),
  `ContextError` (domain class, `code()` ∈ locked `VOCAB`,
  `reason()` token, `next_action()`).

## 5. Contract mappings the controller should verify

- `FEATURE_UNAVAILABLE` reason tokens: `SECONDARY_BOOKS_DISABLED_UNTIL_E02`,
  `FX_DISABLED_UNTIL_E01`, `unsupported_currency:<ISO>`,
  `functional_currency_immutable:<entity>`.
- `INVALID_CURRENCY` from `CurrencyCode::parse` (ValueError layer) and
  `ContextError::invalid_currency`.
- `PERIOD_CLOSED` reasons: `period:<id>:state=<STATE>`,
  `illegal_transition:<FROM>-><TO>`.
- `RETRYABLE_CONFLICT` for serialization losses (unique index, guard row,
  overlap pre-check) — retryable per §6.5 bounded whole-transaction retry.
- `VERSION_CONFLICT` reasons carry `expected_version=<n>` for the
  observability field.
