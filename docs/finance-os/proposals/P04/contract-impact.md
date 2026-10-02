# P04 contract impact

## What P04 nails down (no contract text changes proposed)

- **Precision bounds** (`contracts/v1/precision-and-rounding.md`) are
  implemented exactly: `NUMERIC(28,4)` money, `NUMERIC(28,8)` quantity and
  unit price, `NUMERIC(38,12)` FX rate column, `NUMERIC(9,6)` percentage,
  `DATE` accounting date. No `f32`/`f64` participates anywhere in the type
  surface (construction, arithmetic, serde, storage).
- **Exactness gate**: values exceeding the scale are rejected
  (`ScaleExceeded`) rather than rounded; magnitudes beyond the column
  bounds are rejected (`MagnitudeOverflow`). Trailing-zero excess digits
  are accepted because they carry no information (`1.23000` at scale 4
  ≡ `1.23`).
- **Checked arithmetic**: `checked_add/sub/neg`, `checked_mul`,
  `checked_div` — overflow is `ArithmeticOverflow`, never a wrap.
- **Conversion provenance**: `Money::convert` produces a
  `CurrencyConversion` record = {source, functional, direction, rate +
  provenance slots, rounding_mode=HALF_EVEN, residual} — the replay-shape
  the contract fixes.
- **Period state machine**: `OPEN→SOFT_CLOSED→CLOSED→LOCKED` + privileged
  `CLOSED→OPEN` reopen; `LOCKED` terminal. Close/lock record
  `closed_by_operation`; reopen records `open_operation_id` +
  `reopen_reason`.
- **Lock order**: calendar writes serialize on `book_calendar_guard`
  (`FOR UPDATE` via atomic upsert); posters take `period_guard_for`
  (`FOR SHARE`, `(book_id, period_id)` sorted) — never `FOR KEY SHARE`,
  never check-then-lock.
- **Dimension sets**: content-addressed by canonical digest
  `sha256("ds1|" + sorted "dim:value|"…)`; identity is pure membership —
  label renames and input ordering don't change it. Composite FKs +
  service check pin values to same-entity dimensions.

## Two calibration notes for the controller (not contract changes)

1. **`FxRate` bound is `|v| < 1e4`, not the column's `1e26`.** The
   conversion bound is the one the non-overflow proof needs
   (`|money·rate| < 1e24·1e4 = 1e28 < Decimal::MAX ≈ 7.9e28`). Real FX
   quotes (incl. historical hyperinflation) sit orders of magnitude below
   `1e4`. Stored rates outside it are constructible only by bypassing the
   type — the contract's "reject unsupported magnitudes" principle applied
   at the operation level.
2. **Construction errors sit below the vocabulary.** The locked vocabulary
   has no `VALIDATION_FAILED`-class code, so `ValueError` carries stable
   `reason` tokens (`SCALE_EXCEEDED`, `MAGNITUDE_OVERFLOW`,
   `DECIMAL_OVERFLOW`, `MALFORMED_CURRENCY_CODE`, `CURRENCY_MISMATCH`,
   `UNSUPPORTED_CURRENCY`, `ZERO_RATE`, `IDENTITY_RATE_NOT_ONE`,
   `MINOR_UNITS_FRACTION`, `ZERO_RATE_INVERSE`, `*_PARSE`) and maps to
   vocab codes only where a real member exists (`INVALID_CURRENCY`,
   `FEATURE_UNAVAILABLE`). The API adapter (P05) decides the generic
   client status from `reason`, never from `Display`. If the controller
   wants a vocabulary-level `VALIDATION_FAILED`, that's a contract edit
   for it to make — P04 does not propose one.

## Deliberately deferred (per scope)

- Secondary books and FX conversion execution stay behind
  `FEATURE_UNAVAILABLE` (`SECONDARY_BOOKS_DISABLED_UNTIL_E02`,
  `FX_DISABLED_UNTIL_E01`) — gates E01/E02 own their enablement.
- The posting bridge (journal lines carrying dimension sets, the
  period-guard lock step inside the posting transaction, conversion-record
  persistence) is P07; `period_guard_for` and `record_first_posting` are
  the hooks it calls.
- Error-code → HTTP-status mapping is the API adapter's (P05) job.
