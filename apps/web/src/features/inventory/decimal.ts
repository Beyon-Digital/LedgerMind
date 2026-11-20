//! Exact decimal arithmetic for the stock screens. Quantities and money are
//! decimal text on the wire and stay exact here: whole numbers of a power of ten
//! (`BigInt`), never a binary float. Rounding is the server's: money to four
//! places, halves to the even digit (`stock::round_money`), so the preview a
//! person reads before submitting is the number the server records.

export interface Dec {
  /** The value times 10^scale. */
  units: bigint;
  scale: number;
}

const TEN = 10n;

const pow10 = (n: number): bigint => TEN ** BigInt(n);

/** The scale quantities are held at (`NUMERIC(28,8)`). */
export const QTY_SCALE = 8;
/** The scale money is held at (`NUMERIC(28,4)`). */
export const MONEY_SCALE = 4;

const INTEGER_DIGITS_MAX = 20;

/** Parse plain decimal text: digits with an optional fraction, and a leading
 * minus when `signed`. Returns `null` for anything else (exponents, spaces,
 * thousands separators, more places than `maxScale`). */
export function parseDec(text: string, maxScale: number, signed = false): Dec | null {
  const match = /^(-?)(\d+)(?:\.(\d+))?$/.exec(text.trim());
  if (!match) return null;
  const [, sign, whole = "", fraction = ""] = match;
  if (sign && !signed) return null;
  const trimmedFraction = fraction.replace(/0+$/, "");
  if (trimmedFraction.length > maxScale) return null;
  if (whole.replace(/^0+(?=\d)/, "").length > INTEGER_DIGITS_MAX) return null;
  const scale = trimmedFraction.length;
  const units = BigInt(`${whole}${trimmedFraction}`) * (sign ? -1n : 1n);
  return { units, scale };
}

export function fromInt(n: number): Dec {
  return { units: BigInt(n), scale: 0 };
}

export const ZERO: Dec = { units: 0n, scale: 0 };

function rescale(d: Dec, scale: number): Dec {
  return d.scale >= scale ? d : { units: d.units * pow10(scale - d.scale), scale };
}

export function add(a: Dec, b: Dec): Dec {
  const scale = Math.max(a.scale, b.scale);
  return { units: rescale(a, scale).units + rescale(b, scale).units, scale };
}

export function sub(a: Dec, b: Dec): Dec {
  return add(a, { units: -b.units, scale: b.scale });
}

export function mul(a: Dec, b: Dec): Dec {
  return { units: a.units * b.units, scale: a.scale + b.scale };
}

export function negate(a: Dec): Dec {
  return { units: -a.units, scale: a.scale };
}

export function sign(a: Dec): -1 | 0 | 1 {
  return a.units > 0n ? 1 : a.units < 0n ? -1 : 0;
}

export function compare(a: Dec, b: Dec): -1 | 0 | 1 {
  return sign(sub(a, b));
}

/** Integer division of `n` by a positive `d`, halves to the even quotient. */
function divHalfEven(n: bigint, d: bigint): bigint {
  const negative = n < 0n;
  const abs = negative ? -n : n;
  let q = abs / d;
  const twice = (abs % d) * 2n;
  if (twice > d || (twice === d && q % 2n === 1n)) q += 1n;
  return negative ? -q : q;
}

/** `a` rounded to `scale` places, halves to the even digit. */
export function roundTo(a: Dec, scale: number): Dec {
  if (a.scale <= scale) return rescale(a, scale);
  return { units: divHalfEven(a.units, pow10(a.scale - scale)), scale };
}

/** `numerator / denominator` to `scale` places, halves to even, computed
 * exactly (no intermediate average). `denominator` must be positive. */
export function ratio(numerator: Dec, denominator: Dec, scale: number): Dec {
  // (a / 10^sa) / (b / 10^sb) = a * 10^sb / (b * 10^sa), wanted times 10^scale.
  const top = numerator.units * pow10(denominator.scale + scale);
  const bottom = denominator.units * pow10(numerator.scale);
  return { units: divHalfEven(top, bottom), scale };
}

/** Plain text, trailing zeros dropped: how the server renders a quantity. */
export function formatQty(a: Dec): string {
  const t = trimmed(a);
  return format(t, t.scale);
}

/** Money text with exactly four places, as `format_money` renders it. */
export function formatMoney(a: Dec): string {
  return format(roundTo(a, MONEY_SCALE), MONEY_SCALE);
}

function trimmed(a: Dec): Dec {
  let { units, scale } = a;
  while (scale > 0 && units % TEN === 0n) {
    units /= TEN;
    scale -= 1;
  }
  return { units, scale };
}

function format(a: Dec, scale: number): string {
  const fixed = rescale(a, scale);
  const negative = fixed.units < 0n;
  const digits = (negative ? -fixed.units : fixed.units).toString().padStart(scale + 1, "0");
  const whole = digits.slice(0, digits.length - scale);
  const fraction = digits.slice(digits.length - scale);
  const text = scale > 0 ? `${whole}.${fraction}` : whole;
  return negative && fixed.units !== 0n ? `-${text}` : text;
}

/** The value `qty` units add at `unitCost` each: `round4(qty * unitCost)`. */
export function inboundValue(qty: Dec, unitCost: Dec): Dec {
  return roundTo(mul(qty, unitCost), MONEY_SCALE);
}

/** The value taking `qty` units out of a balance of (`onHand`, `value`)
 * removes: the whole value when it empties the balance, otherwise
 * `round4(qty * value / onHand)` (`stock::outbound_cost`). */
export function outboundValue(qty: Dec, onHand: Dec, value: Dec): Dec {
  if (compare(qty, onHand) === 0) return roundTo(value, MONEY_SCALE);
  if (sign(onHand) <= 0) return ZERO;
  return ratio(mul(qty, value), onHand, MONEY_SCALE);
}
