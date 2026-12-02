/** Number formatting for report charts and tables. Money arrives as exact decimal
 * strings; Intl formats a decimal string exactly where the engine supports it
 * (and as a number where it does not). */

export type AmountMode = "full" | "compact";

const cache = new Map<string, Intl.NumberFormat>();

const localeFor = (currency: string | null): string => (currency === "INR" ? "en-IN" : "en-US");

function formatter(currency: string | null, mode: AmountMode): Intl.NumberFormat | null {
  const key = `${currency ?? ""}|${mode}`;
  const known = cache.get(key);
  if (known) return known;
  const locale = localeFor(currency);
  try {
    let made: Intl.NumberFormat;
    if (currency) {
      const base = new Intl.NumberFormat(locale, { style: "currency", currency });
      const digits = base.resolvedOptions().minimumFractionDigits ?? 2;
      made =
        mode === "compact"
          ? new Intl.NumberFormat(locale, {
              style: "currency",
              currency,
              notation: "compact",
              maximumFractionDigits: 1,
            })
          : new Intl.NumberFormat(locale, {
              style: "currency",
              currency,
              minimumFractionDigits: digits,
              maximumFractionDigits: Math.max(digits, 4),
            });
    } else {
      made =
        mode === "compact"
          ? new Intl.NumberFormat(locale, { notation: "compact", maximumFractionDigits: 1 })
          : new Intl.NumberFormat(locale, { maximumFractionDigits: 4 });
    }
    cache.set(key, made);
    return made;
  } catch {
    // An unknown currency code: fall back to plain numbers.
    return null;
  }
}

/** A number or exact decimal string, written for people. */
export function formatAmount(
  value: number | string,
  currency: string | null,
  mode: AmountMode = "full",
): string {
  const format = formatter(currency, mode) ?? formatter(null, mode);
  if (!format) return String(value);
  try {
    return format.format(value as number);
  } catch {
    return String(value);
  }
}

/** A string as a finite number, for geometry only; anything else is 0. */
export function toNumber(value: unknown): number {
  const n = typeof value === "number" ? value : typeof value === "string" ? Number(value) : NaN;
  return Number.isFinite(n) ? n : 0;
}
