/** True iff `value` is a well-formed Monetary_String under the scale-4 codec
 * (optional sign, digits, optional fractional part) — the same acceptance
 * rule `scaledMoney` applies before truncation. */
export function isMoneyString(value: string | undefined | null): boolean {
  return /^-?\d+(\.\d+)?$/.test((value ?? "").trim());
}

/** Parse a Monetary_String into a fixed-point bigint (scale 4) without float drift. */
export function scaledMoney(value: string | undefined | null): bigint {
  const trimmed = (value ?? "").trim();
  if (!/^-?\d+(\.\d+)?$/.test(trimmed)) return 0n;
  const negative = trimmed.startsWith("-");
  const [whole = "0", frac = ""] = trimmed.replace("-", "").split(".");
  const scaled = BigInt(whole) * 10000n + BigInt((frac + "0000").slice(0, 4));
  return negative ? -scaled : scaled;
}

/** Render a scale-4 bigint as a grouped Monetary_String. */
export function formatScaled(total: bigint): string {
  const negative = total < 0n;
  const abs = negative ? -total : total;
  const whole = abs / 10000n;
  const frac = String(abs % 10000n).padStart(4, "0");
  const grouped = whole.toString().replace(/\B(?=(\d{3})+(?!\d))/g, ",");
  return `${negative ? "-" : ""}${grouped}.${frac}`;
}

/** Sum string-encoded Monetary_Strings without binary float drift. */
export function sumMoney(values: Array<string | undefined | null>): string {
  let total = 0n;
  for (const value of values) total += scaledMoney(value);
  return formatScaled(total);
}
