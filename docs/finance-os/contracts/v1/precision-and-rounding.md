# Contract: value types, precision, and rounding (v1)

Locked in P01. Normative source: handoff §5.3, §10.3. Applies to every new
module; legacy endpoints keep `Monetary_String` 4-fractional-digit rendering
(`render::format_money`) unchanged.

## Types (newtypes, no bare Decimal in domain signatures)

`Money` (amount + currency, always paired), `CurrencyCode` (ISO 4217),
`Quantity`, `UnitPrice`, `FxRate`, `Percentage`, `AccountingDate`.

## Precision bounds (P04 implements; boundary tests required)

| Type | Storage | Fractional scale | Notes |
|---|---|---|---|
| Money | `NUMERIC(28,4)` | 4 | checked ops; reject magnitude overflow, never round silently |
| Quantity | `NUMERIC(28,8)` | 8 | separate scale from money |
| UnitPrice | `NUMERIC(28,8)` | 8 | multiplication overflow must be proven impossible or rejected |
| FxRate | `NUMERIC(38,12)` | 12 | never reuse money's scale for rates |
| Percentage | `NUMERIC(9,6)` | 6 | policy/tax inputs |
| AccountingDate | `DATE` | — | local entity accounting timezone context |

## Rules

- No `f32`/`f64`/JS `Number` in financial paths; no parse-errors-to-zero.
- Conversion record stores source amount/currency, functional
  amount/currency, direction, rate + value date + source + version, rounding
  mode, and rounding residual. Replays never fetch a fresh rate.
- Provider minor-units conversion happens only at the provider boundary using
  configured currency metadata; inexact conversion beyond the approved
  rounding rule is rejected.
- Document totals = sum of line net/tax/approved adjustments under one
  rounding policy; residuals are explicit and allocated deterministically
  (§10.3) — never parked in a generic suspense account.
- Functional currency is immutable after first posting; change is a
  controlled migration event, not a preference edit.
