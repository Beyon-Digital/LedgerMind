/**
 * Exact credit arithmetic. Credits travel as decimal strings. Here they become BigInt
 * micro-credits (six decimal places) for every sum, comparison and product, and go back to
 * strings for display and requests. No credit value is ever a JavaScript float.
 */
import type { AmountCheck } from "./money";

export const CREDIT_DECIMALS = 6;
const SCALE = 1_000_000n;
/** Longest whole-number part accepted in a form field. */
const MAX_INTEGER_DIGITS = 12;
/** The multiplier is above zero and at most this. */
const MAX_MULTIPLIER_MICRO = 1000n * SCALE;

const SIGNED = /^([+-]?)(\d+)(?:\.(\d+))?$/;
const UNSIGNED = /^\d+(?:\.\d+)?$/;

/**
 * "12.5" becomes 12500000n. Digits past the sixth place are rounded half away from zero.
 * Returns null for anything that is not a plain decimal.
 */
export function toMicro(value: string): bigint | null {
  const match = SIGNED.exec(value.trim());
  if (!match) return null;
  const [, sign = "", integer = "0", fraction = ""] = match;
  let micro = BigInt(integer) * SCALE + BigInt(fraction.padEnd(CREDIT_DECIMALS, "0").slice(0, 6));
  if (fraction.length > CREDIT_DECIMALS && fraction.charCodeAt(CREDIT_DECIMALS) >= 53) micro += 1n;
  return sign === "-" ? -micro : micro;
}

/** The canonical wire form: always six decimals ("12.500000", "-0.250000"). */
export function fromMicro(micro: bigint): string {
  const negative = micro < 0n;
  const abs = negative ? -micro : micro;
  const fraction = (abs % SCALE).toString().padStart(CREDIT_DECIMALS, "0");
  return `${negative ? "-" : ""}${abs / SCALE}.${fraction}`;
}

/** "1.200000" becomes "1.2" and "3.000000" becomes "3", for editing in a form field. */
export function trimDecimal(value: string): string {
  const micro = toMicro(value);
  if (micro === null) return value;
  return fromMicro(micro)
    .replace(/(\.\d*?)0+$/, "$1")
    .replace(/\.$/, "");
}

export interface FormatOptions {
  /** Prefix "+" on a positive value. A negative value always shows "-". */
  signed?: boolean;
}

/**
 * Grouped integer part, at least two decimals, and a third to sixth decimal only when it
 * is not zero: "123.450000" is "123.45", "0.000125" stays "0.000125".
 */
export function formatCredits(value: string | bigint, options: FormatOptions = {}): string {
  const micro = typeof value === "bigint" ? value : toMicro(value);
  if (micro === null) return String(value);
  const negative = micro < 0n;
  const [integer = "0", fraction = ""] = fromMicro(negative ? -micro : micro).split(".");
  let shown = fraction.replace(/0+$/, "");
  if (shown.length < 2) shown = shown.padEnd(2, "0");
  const sign = negative ? "-" : options.signed && micro > 0n ? "+" : "";
  return `${sign}${BigInt(integer).toLocaleString("en-US")}.${shown}`;
}

/** `a + b` as a canonical string, or null when either is not a decimal. */
export function addCredits(a: string, b: string): string | null {
  const left = toMicro(a);
  const right = toMicro(b);
  return left === null || right === null ? null : fromMicro(left + right);
}

/** Sum of decimal strings. Entries that are not decimals count as zero. */
export function sumCredits(values: readonly (string | null | undefined)[]): string {
  let total = 0n;
  for (const value of values) total += (value ? toMicro(value) : null) ?? 0n;
  return fromMicro(total);
}

export interface CreditPricing {
  /** Credits per 1000 prompt tokens. Null or empty means no rate. */
  input: string | null;
  output: string | null;
  multiplier: string;
}

export interface TokenCounts {
  prompt: number;
  completion: number;
}

function wholeTokens(count: number): bigint | null {
  return Number.isSafeInteger(count) && count >= 0 ? BigInt(count) : null;
}

/**
 * credits = (prompt / 1000 x input rate + completion / 1000 x output rate) x multiplier,
 * rounded half up to six decimals. Returns micro-credits, or null when a figure is invalid.
 */
export function creditCost(tokens: TokenCounts, pricing: CreditPricing): bigint | null {
  const prompt = wholeTokens(tokens.prompt);
  const completion = wholeTokens(tokens.completion);
  const input = pricing.input?.trim() ? toMicro(pricing.input) : 0n;
  const output = pricing.output?.trim() ? toMicro(pricing.output) : 0n;
  const multiplier = toMicro(pricing.multiplier);
  if (prompt === null || completion === null) return null;
  if (input === null || output === null || multiplier === null) return null;
  if (input < 0n || output < 0n || multiplier <= 0n) return null;
  const numerator = (input * prompt + output * completion) * multiplier;
  const denominator = 1000n * SCALE;
  return (numerator * 2n + denominator) / (2n * denominator);
}

/** True when neither rate is set, so a run on the model costs nothing. */
export function isUnpriced(pricing: Pick<CreditPricing, "input" | "output">): boolean {
  return !pricing.input?.trim() && !pricing.output?.trim();
}

function digitsAndPlaces(value: string): { integer: string; places: number } {
  const [integer = "", fraction = ""] = value.replace(/^[+-]/, "").split(".");
  return { integer: integer.replace(/^0+/, ""), places: fraction.length };
}

/** A rate per 1000 tokens: empty (no rate) or a decimal of zero or more, with at most 6 places. */
export function validateCreditRate(input: string): AmountCheck {
  const value = input.trim();
  if (!value) return { ok: true };
  if (!UNSIGNED.test(value)) {
    return { ok: false, message: "Use digits and an optional decimal point, for example 1.25." };
  }
  const { integer, places } = digitsAndPlaces(value);
  if (places > CREDIT_DECIMALS) return { ok: false, message: "Use at most 6 decimal places." };
  if (integer.length > MAX_INTEGER_DIGITS) return { ok: false, message: "Rate is too large." };
  return { ok: true };
}

/** The multiplier: required, above 0, at most 1000, at most 6 places. */
export function validateCreditMultiplier(input: string): AmountCheck {
  const value = input.trim();
  if (!value) return { ok: false, message: "Enter a multiplier." };
  if (!UNSIGNED.test(value)) {
    return { ok: false, message: "Use digits and an optional decimal point, for example 1.5." };
  }
  if (digitsAndPlaces(value).places > CREDIT_DECIMALS) {
    return { ok: false, message: "Use at most 6 decimal places." };
  }
  const micro = toMicro(value);
  if (micro === null || micro <= 0n) {
    return { ok: false, message: "Multiplier must be greater than zero." };
  }
  if (micro > MAX_MULTIPLIER_MICRO) {
    return { ok: false, message: "Multiplier cannot be more than 1000." };
  }
  return { ok: true };
}

/** A signed credit adjustment: not zero, at most 6 places. A leading "+" is allowed. */
export function validateCreditAdjustment(input: string): AmountCheck {
  const value = input.trim();
  if (!value) return { ok: false, message: "Enter an amount." };
  if (!SIGNED.test(value)) {
    return {
      ok: false,
      message: "Use digits with an optional sign and decimal point, for example 50 or -12.5.",
    };
  }
  const { integer, places } = digitsAndPlaces(value);
  if (places > CREDIT_DECIMALS) return { ok: false, message: "Use at most 6 decimal places." };
  if (integer.length > MAX_INTEGER_DIGITS) return { ok: false, message: "Amount is too large." };
  if (!/[1-9]/.test(value)) return { ok: false, message: "Amount cannot be zero." };
  return { ok: true };
}

/** The adjustment as sent: trimmed, without a leading "+". The digits stay exactly as typed. */
export function adjustmentForRequest(input: string): string {
  return input.trim().replace(/^\+/, "");
}
