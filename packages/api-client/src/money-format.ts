//! The one way an amount of money is written on screen, web and native:
//! "₹2,26,000.00", "-$12.345", "AED 1,000.00". Display only: never send the
//! result to the server, put it in a form field, export it or compare it.
//!
//! The amount is text from end to end. Nothing is parsed to a number, rounded or
//! cut off, and grouping is done by hand because Hermes' `Intl` cannot be relied
//! on.

/** Only symbols that name one currency. Everything else shows its ISO code, so
 * two currencies never look the same. */
const SYMBOLS: Record<string, string> = {
  AUD: "A$",
  BDT: "৳",
  BRL: "R$",
  CAD: "CA$",
  CNY: "CN¥",
  EUR: "€",
  GBP: "£",
  HKD: "HK$",
  ILS: "₪",
  INR: "₹",
  JPY: "¥",
  KRW: "₩",
  MXN: "MX$",
  NGN: "₦",
  NZD: "NZ$",
  PHP: "₱",
  SGD: "S$",
  THB: "฿",
  TWD: "NT$",
  UAH: "₴",
  USD: "$",
  VND: "₫",
};

/** ISO 4217 minor units that are not two. */
const DECIMALS: Record<string, number> = {
  BHD: 3,
  BIF: 0,
  CLF: 4,
  CLP: 0,
  DJF: 0,
  GNF: 0,
  IQD: 3,
  ISK: 0,
  JOD: 3,
  JPY: 0,
  KMF: 0,
  KRW: 0,
  KWD: 3,
  LYD: 3,
  OMR: 3,
  PYG: 0,
  RWF: 0,
  TND: 3,
  UGX: 0,
  UYW: 4,
  VND: 0,
  VUV: 0,
  XAF: 0,
  XOF: 0,
  XPF: 0,
};

const AMOUNT = /^(-?)(\d+)(?:\.(\d+))?$/;
const NBSP = " ";

/** Thousands, or for INR the last three digits and then twos. */
function group(digits: string, indian: boolean): string {
  if (digits.length <= 3) return digits;
  const size = indian ? 2 : 3;
  const parts = [digits.slice(-3)];
  for (let end = digits.length - 3; end > 0; end -= size) {
    parts.unshift(digits.slice(Math.max(0, end - size), end));
  }
  return parts.join(",");
}

// Plain loops, not `/0+$/`: that pattern backtracks over a long run of zeros
// that is followed by another digit, and the amount is text from outside.
function withoutTrailingZeros(digits: string): string {
  let end = digits.length;
  while (end > 0 && digits.charCodeAt(end - 1) === 48) end -= 1;
  return digits.slice(0, end);
}

/** Leading zeros go, but the last digit always stays ("000" is "0"). */
function withoutLeadingZeros(digits: string): string {
  let start = 0;
  while (start < digits.length - 1 && digits.charCodeAt(start) === 48)
    start += 1;
  return digits.slice(start);
}

/** A decimal string written for a person. The currency's usual decimals are
 * always shown; further digits are kept whenever they are not zero. Text that is
 * not a plain decimal comes back as it was received. Without a currency the
 * amount is grouped and carries no symbol. */
export function formatMoney(amount: string, currency?: string | null): string {
  const match = AMOUNT.exec(amount.trim());
  if (!match) return amount;
  const [, minus = "", rawWhole = "", rawFraction = ""] = match;
  const code = (currency ?? "").trim().toUpperCase();
  const whole = withoutLeadingZeros(rawWhole);
  const fraction = withoutTrailingZeros(rawFraction).padEnd(
    DECIMALS[code] ?? 2,
    "0",
  );
  const symbol = SYMBOLS[code] ?? (code ? `${code}${NBSP}` : "");
  const negative = minus !== "" && /[1-9]/.test(whole + fraction);
  const digits = group(whole, code === "INR");
  return `${negative ? "-" : ""}${symbol}${digits}${fraction ? `.${fraction}` : ""}`;
}
