import Decimal from "decimal.js";

/**
 * Decimal_Engine — the sole exact-decimal arithmetic, comparison, and
 * formatting utility for the Web_App.
 *
 * Every monetary value is a {@link MonetaryString}: an exact, string-encoded
 * decimal (for example `"1200.0000"`). No monetary value is ever represented,
 * compared, summed, formatted, or parsed through a JavaScript `number` /
 * IEEE-754 binary float (Requirements 2.1, 2.3). All arithmetic flows through
 * `decimal.js`, configured here with enough precision to cover the
 * `NUMERIC(28,4)` money domain without intermediate rounding.
 */

/**
 * The money domain is `NUMERIC(28,4)`: up to 28 significant digits with 4
 * fractional digits. `decimal.js` rounds the result of an operation to
 * `precision` significant digits, so we clone a high-precision constructor to
 * guarantee sums across the full domain are exact (never silently rounded).
 */
const MoneyDecimal = Decimal.clone({
  precision: 100,
  // Display rounding only ever applies when a caller hands us a value with
  // more than 4 fractional digits, which is outside the canonical domain.
  rounding: Decimal.ROUND_HALF_UP,
});

/** The fixed number of fractional digits in the canonical money domain. */
const SCALE = 4;

/**
 * A branded exact-decimal monetary value. The brand exists only at the type
 * level so the compiler rejects accidental `number` coercion; at runtime a
 * `MonetaryString` is an ordinary string.
 */
export type MonetaryString = string & { readonly __brand: "MonetaryString" };

/**
 * Returns `true` iff `value` is a valid, finite decimal string suitable as a
 * `MonetaryString`. `NaN`, `Infinity`, the empty string, and any non-decimal
 * text are rejected. This is the type guard that lets callers brand a string
 * without coercing it to a number (Requirement 2.5).
 */
export function isMonetaryString(value: string): value is MonetaryString {
  if (typeof value !== "string" || value.trim() === "") {
    return false;
  }
  try {
    const d = new MoneyDecimal(value);
    return d.isFinite();
  } catch {
    return false;
  }
}

/**
 * Brands `value` as a {@link MonetaryString}, throwing if it is not a valid
 * finite decimal string. Never substitutes a numeric approximation
 * (Requirements 2.1, 2.5).
 */
export function asMonetary(value: string): MonetaryString {
  if (!isMonetaryString(value)) {
    throw new TypeError(`Invalid MonetaryString: ${JSON.stringify(value)}`);
  }
  return value;
}

/**
 * Normalizes a `decimal.js` value to a canonical, non-exponential decimal
 * string. `toFixed()` with no argument preserves every fractional digit and
 * never uses exponential notation, so the full precision of the value is kept.
 */
function normalize(d: Decimal): MonetaryString {
  return d.toFixed() as MonetaryString;
}

/**
 * Exact-decimal sum of any number of `MonetaryString`s. Computed entirely via
 * `decimal.js`; no intermediate is ever a JS `number` (Requirements 2.3, 8.3).
 * The empty sum is `"0"`.
 */
export function addMoney(values: readonly MonetaryString[]): MonetaryString {
  const total = values.reduce(
    (acc, v) => acc.plus(new MoneyDecimal(v)),
    new MoneyDecimal(0),
  );
  return normalize(total);
}

/**
 * Exact-decimal difference `a - b`. Computed entirely via `decimal.js`; no
 * intermediate is ever a JS `number` (Requirements 2.3, 8.3). Used by the
 * `Journal_Entry_Form` to derive the debit/credit difference for the balance
 * gate (Req 8.2).
 */
export function subtractMoney(a: MonetaryString, b: MonetaryString): MonetaryString {
  return normalize(new MoneyDecimal(a).minus(new MoneyDecimal(b)));
}

/**
 * Exact-decimal comparison: `-1` if `a < b`, `0` if equal, `1` if `a > b`.
 * Compares decimal values, independent of formatting (Requirement 2.4).
 */
export function compareMoney(a: MonetaryString, b: MonetaryString): -1 | 0 | 1 {
  return new MoneyDecimal(a).comparedTo(new MoneyDecimal(b)) as -1 | 0 | 1;
}

/**
 * Exact-decimal equality. `equalsMoney(a, b)` is `true` iff `a` and `b` denote
 * the same exact decimal, regardless of how either is formatted
 * (Requirement 2.4).
 */
export function equalsMoney(a: MonetaryString, b: MonetaryString): boolean {
  return compareMoney(a, b) === 0;
}

/**
 * Renders a `MonetaryString` for display: thousands-grouped integer part and a
 * fixed {@link SCALE}-digit fraction (for example `"1,200.0000"`,
 * `"-3,450.7500"`). The grouping and fixed scale are presentation only — the
 * exact value is recoverable via {@link parseDisplay} (Requirements 2.2, 2.4).
 */
export function formatMoney(value: MonetaryString): string {
  const fixed = new MoneyDecimal(value).toFixed(SCALE);
  const negative = fixed.startsWith("-");
  const unsigned = negative ? fixed.slice(1) : fixed;
  // toFixed(SCALE) with SCALE > 0 always yields an integer part and a
  // SCALE-digit fraction, so both segments are present.
  const [intPart = "0", fracPart = ""] = unsigned.split(".");
  const grouped = intPart.replace(/\B(?=(\d{3})+(?!\d))/g, ",");
  return `${negative ? "-" : ""}${grouped}.${fracPart}`;
}

/**
 * Inverse of {@link formatMoney}: strips grouping separators and recovers the
 * exact canonical decimal value as a `MonetaryString`. For any `MonetaryString`
 * `v` in the money domain, `parseDisplay(formatMoney(v))` denotes the same
 * exact decimal as `v` with no lost fractional digits (Requirements 2.4, 8.4).
 * Throws (never approximates) if the display text is not a valid decimal
 * (Requirement 2.5).
 */
export function parseDisplay(display: string): MonetaryString {
  const cleaned = display.replace(/,/g, "");
  if (!isMonetaryString(cleaned)) {
    throw new TypeError(`Invalid display value: ${JSON.stringify(display)}`);
  }
  return normalize(new MoneyDecimal(cleaned));
}
