/**
 * Exact money handling. Amounts travel as decimal strings with four fractional digits
 * ("499.0000"). Nothing here converts them to a JavaScript number: values are split
 * on the decimal point and the integer part is grouped through BigInt, so digits
 * beyond 2^53 survive.
 */

const DECIMAL = /^(-?)(\d+)(?:\.(\d+))?$/;

/** Largest integer digits the NUMERIC(28,4) money column can hold. */
const MAX_INTEGER_DIGITS = 24;

export function formatDecimal(amount: string, locale?: string): string {
  const match = DECIMAL.exec(amount.trim());
  if (!match) return amount;
  const [, sign = "", integer = "0", fraction = ""] = match;
  const grouped = BigInt(integer).toLocaleString(locale ?? "en-US");
  // Show at least two decimals, keep a third or fourth digit only when it is not zero.
  let shown = fraction.replace(/0+$/, "");
  if (shown.length < 2) shown = shown.padEnd(2, "0");
  return `${sign}${grouped}.${shown}`;
}

/** "INR 499.00". The ISO code is used instead of a symbol so no locale math is needed. */
export function formatMoney(amount: string, currency: string, locale?: string): string {
  return `${currency} ${formatDecimal(amount, locale)}`;
}

export interface AmountCheck {
  ok: boolean;
  message?: string;
}

/** Client-side mirror of the contract: decimal string, greater than zero, at most 4 dp. */
export function validatePriceAmount(input: string): AmountCheck {
  const value = input.trim();
  if (!value) return { ok: false, message: "Enter an amount." };
  if (!/^\d+(\.\d+)?$/.test(value)) {
    return { ok: false, message: "Use digits and an optional decimal point, for example 499.00." };
  }
  const [integer = "", fraction = ""] = value.split(".");
  if (fraction.length > 4) return { ok: false, message: "Use at most 4 decimal places." };
  if (integer.replace(/^0+/, "").length > MAX_INTEGER_DIGITS) {
    return { ok: false, message: "Amount is too large." };
  }
  if (!/[1-9]/.test(value)) return { ok: false, message: "Amount must be greater than zero." };
  return { ok: true };
}

export function validateCurrency(input: string): AmountCheck {
  return /^[A-Z]{3}$/.test(input.trim())
    ? { ok: true }
    : { ok: false, message: "Use a 3-letter ISO currency code in capitals, for example INR." };
}

export function validatePlanCode(input: string): AmountCheck {
  return /^[a-z0-9][a-z0-9_-]{1,62}$/.test(input)
    ? { ok: true }
    : {
        ok: false,
        message:
          "Use 2 to 63 characters: lower-case letters, digits, hyphens or underscores, starting with a letter or digit.",
      };
}
