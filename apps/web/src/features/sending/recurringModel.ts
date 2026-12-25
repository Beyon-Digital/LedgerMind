//! The lines of a recurring invoice as they are entered. What a stored line
//! holds beyond these boxes (its item, account, unit, discount) is kept.

import type { RecurringLine } from "@finops/api-client";

import { badAmount, plainAmount } from "../setup/openingModel";

export const NO_TAX = "none";

export interface LineEntry {
  key: number;
  description: string;
  quantity: string;
  unit_price: string;
  tax_code: string;
  kept: Partial<RecurringLine>;
}

let made = 0;
export const blankLine = (): LineEntry => ({
  key: (made += 1),
  description: "",
  quantity: "1",
  unit_price: "",
  tax_code: NO_TAX,
  kept: {},
});

/** "2.0000" is "2" in a box a person edits. */
const trimmed = (amount: string): string =>
  amount.includes(".") ? amount.replace(/0+$/, "").replace(/\.$/, "") : amount;

export const entriesOf = (lines: readonly RecurringLine[] | null): LineEntry[] =>
  lines?.length
    ? lines.map((line) => ({
        key: (made += 1),
        description: line.description,
        quantity: trimmed(line.quantity),
        unit_price: trimmed(line.unit_price),
        tax_code: line.tax_code ?? NO_TAX,
        kept: line,
      }))
    : [blankLine()];

const positive = (text: string): boolean =>
  text.trim() !== "" && !badAmount(text) && !/^0*(\.0*)?$/.test(plainAmount(text));

export const lineProblem = (line: LineEntry): string | null => {
  if (!line.description.trim()) return "Say what it is for.";
  if (!positive(line.quantity)) return "Enter a quantity above zero.";
  if (!positive(line.unit_price)) return "Enter a price above zero.";
  return null;
};

export const toLines = (lines: readonly LineEntry[]): RecurringLine[] =>
  lines.map((line) => ({
    ...line.kept,
    description: line.description.trim(),
    quantity: plainAmount(line.quantity),
    unit_price: plainAmount(line.unit_price),
    tax_code: line.tax_code === NO_TAX ? null : line.tax_code,
  }));

/** Quantity times price, exact to four decimals and rounded half up, as text.
 * A guide before saving: the server works out the amount that counts. */
export function linesTotal(lines: readonly LineEntry[]): string {
  const scaled = (text: string): bigint => {
    const [whole = "0", fraction = ""] = plainAmount(text).split(".");
    return BigInt(whole + fraction.padEnd(4, "0").slice(0, 4));
  };
  let total = 0n;
  for (const line of lines) {
    if (badAmount(line.quantity) || badAmount(line.unit_price)) continue;
    if (!line.quantity.trim() || !line.unit_price.trim()) continue;
    const net = (scaled(line.quantity) * scaled(line.unit_price) + 5000n) / 10000n;
    total += net;
  }
  const digits = String(total).padStart(5, "0");
  return `${digits.slice(0, -4)}.${digits.slice(-4)}`;
}
