//! The opening balances as they are being entered. Amounts stay the text the
//! person typed; sums are exact integers from the shared client.

import {
  isMoneyString,
  type OpeningBatch,
  type OpeningItem,
  type OpeningLine,
} from "@finops/api-client";
import type { PickerItem } from "@finops/ui/primitives";

export type ItemSide = "receivables" | "payables";
export type LineSide = "debit" | "credit";

export interface LineEntry {
  debit: string;
  credit: string;
}

export interface ItemEntry {
  key: string;
  party: PickerItem | null;
  reference: string;
  document_date: string | null;
  due_date: string | null;
  amount: string;
}

export interface OpeningEntry {
  as_of_date: string | null;
  /** By account number. */
  lines: Record<string, LineEntry>;
  receivables: ItemEntry[];
  payables: ItemEntry[];
}

export const emptyEntry = (asOf: string | null): OpeningEntry => ({
  as_of_date: asOf,
  lines: {},
  receivables: [],
  payables: [],
});

let made = 0;
export const blankItem = (): ItemEntry => ({
  key: `item-${(made += 1)}`,
  party: null,
  reference: "",
  document_date: null,
  due_date: null,
  amount: "",
});

/** The amount without grouping: "1,50,000.5" is "150000.5". */
export const plainAmount = (text: string): string => text.replace(/[,\s]/g, "");

/** Whether a person can be told this is not an amount: anything typed that is
 * not digits with up to four decimals. */
export function badAmount(text: string): boolean {
  const plain = plainAmount(text);
  return plain !== "" && (!isMoneyString(plain) || !/^\d+(\.\d{1,4})?$/.test(plain));
}

const isBlank = (item: ItemEntry): boolean =>
  !item.party &&
  !item.reference.trim() &&
  !item.document_date &&
  !item.due_date &&
  !item.amount.trim();

/** Enter one side of an account. An account has a debit or a credit, so
 * entering one clears the other. */
export function withLine(
  entry: OpeningEntry,
  account: string,
  side: LineSide,
  text: string,
): OpeningEntry {
  const next: LineEntry =
    side === "debit"
      ? { debit: text, credit: text ? "" : (entry.lines[account]?.credit ?? "") }
      : { credit: text, debit: text ? "" : (entry.lines[account]?.debit ?? "") };
  const lines = { ...entry.lines, [account]: next };
  if (!next.debit && !next.credit) delete lines[account];
  return { ...entry, lines };
}

/** What is sent: the accounts and documents with something in them. */
export function toBatch(entry: OpeningEntry): OpeningBatch {
  const lines = Object.entries(entry.lines)
    .sort(([a], [b]) => a.localeCompare(b))
    .map(
      ([account_number, line]): OpeningLine =>
        line.debit
          ? { account_number, debit: plainAmount(line.debit) }
          : { account_number, credit: plainAmount(line.credit) },
    );
  const items = (rows: readonly ItemEntry[]): OpeningItem[] =>
    rows
      .filter((row) => !isBlank(row))
      .map((row) => ({
        party_id: row.party?.id ?? "",
        reference: row.reference.trim(),
        document_date: row.document_date ?? "",
        due_date: row.due_date ?? "",
        amount: plainAmount(row.amount),
      }));
  return {
    as_of_date: entry.as_of_date ?? "",
    lines,
    receivables: items(entry.receivables),
    payables: items(entry.payables),
  };
}

export function hasEntries(entry: OpeningEntry): boolean {
  return (
    Object.keys(entry.lines).length > 0 ||
    entry.receivables.some((row) => !isBlank(row)) ||
    entry.payables.some((row) => !isBlank(row))
  );
}

/** Everything the server needs to be able to read the batch at all. */
export function isReadable(entry: OpeningEntry): boolean {
  const whole = (row: ItemEntry): boolean =>
    isBlank(row) ||
    (row.party !== null &&
      row.document_date !== null &&
      row.due_date !== null &&
      row.amount.trim() !== "" &&
      !badAmount(row.amount));
  return (
    entry.as_of_date !== null &&
    hasEntries(entry) &&
    Object.values(entry.lines).every((line) => !badAmount(line.debit) && !badAmount(line.credit)) &&
    entry.receivables.every(whole) &&
    entry.payables.every(whole)
  );
}

/** The first day of the financial year `today` falls in. */
export function yearStart(today: string, startMonth: number): string {
  const [year = 0, month = 1] = today.split("-").map(Number);
  const first = month >= startMonth ? year : year - 1;
  return `${first}-${String(startMonth).padStart(2, "0")}-01`;
}

/** A gap in words: how much, and which side has more. */
export function gapSide(difference: string): "balanced" | "debit" | "credit" {
  if (/^-?0*(\.0*)?$/.test(difference)) return "balanced";
  return difference.startsWith("-") ? "credit" : "debit";
}

export const unsigned = (amount: string): string => amount.replace(/^-/, "");
