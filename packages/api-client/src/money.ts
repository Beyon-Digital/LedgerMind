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

/** Wire strings can carry a signed zero ("-0.0000") for rows that are
 * exactly zero — display the unsigned form. Sign on a nonzero value is
 * preserved verbatim. */
export function displayMoney(value: string): string {
  return value.startsWith("-") && scaledMoney(value) === 0n
    ? value.slice(1)
    : value;
}

/** `reporting/overview` activity rows are journal LINES (one row per
 * account leg), so a single journal surfaces several identical-looking
 * rows. Collapse to one row per journal entry: first occurrence's
 * timestamp/description, amount = the journal's total debits (equal to
 * its total credits in a balanced entry). Input order is preserved. */
export function rollupJournalLines<
  T extends {
    journal_entry_id: string;
    posted_at: string;
    description: string;
    debit_amount: string;
  },
>(
  rows: T[],
): Array<{
  journal_entry_id: string;
  posted_at: string;
  description: string;
  amount: string;
}> {
  const order: string[] = [];
  const first = new Map<string, T>();
  const totals = new Map<string, bigint>();
  for (const row of rows) {
    if (!first.has(row.journal_entry_id)) {
      first.set(row.journal_entry_id, row);
      totals.set(row.journal_entry_id, 0n);
      order.push(row.journal_entry_id);
    }
    totals.set(
      row.journal_entry_id,
      totals.get(row.journal_entry_id)! + scaledMoney(row.debit_amount),
    );
  }
  return order.map((id) => {
    const row = first.get(id)!;
    return {
      journal_entry_id: id,
      posted_at: row.posted_at,
      description: row.description,
      amount: formatScaled(totals.get(id)!),
    };
  });
}
