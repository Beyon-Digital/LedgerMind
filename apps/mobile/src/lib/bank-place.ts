//! A bank account's place in the books: the ledger account its payments post
//! against. Without one nothing on its statement can be filed, linked or paid.
//! The person is never asked for it: the business's own "Bank" account is used
//! the first time, and every other bank gets one of its own beside it.

import type { JsonRecord } from "@finops/api-client";

import { attemptKey } from "./attempt-key";
import { listBookAccounts, type BookAccount } from "./finance";
import { read } from "./items";
import { getEntityProfile } from "./preferences";
import { CommandRefused, runCommand } from "./standard";

interface BankRow {
  bank_account_id: string;
  display_name: string;
  currency: string;
  posting_role: string;
  ledger_account_id: string | null;
  clearing_account_id: string | null;
  row_version: number;
}

const placeOf = (row: BankRow) =>
  row.posting_role === "CLEARING"
    ? (row.clearing_account_id ?? row.ledger_account_id)
    : (row.ledger_account_id ?? row.clearing_account_id);

const banks = async () =>
  (await read<{ items: BankRow[] }>("banking/list_accounts")).items;

/** The number a new account gets: the first free one after the last bank. */
export function nextNumber(chart: readonly BookAccount[]): string {
  const used = new Set(chart.map((account) => account.account_number));
  const from = chart
    .filter(
      (account) => isBank(account) && /^\d{1,9}$/.test(account.account_number),
    )
    .reduce(
      (most, account) => Math.max(most, Number(account.account_number)),
      1199,
    );
  let next = from + 1;
  while (used.has(String(next))) next += 1;
  return String(next);
}

const isBank = (account: BookAccount) =>
  account.account_type.toUpperCase() === "ASSET" &&
  /\bbank\b/i.test(account.account_name);

/** An account of the chart no other bank uses, or `null` to make one. */
export function freePlace(
  chart: readonly BookAccount[],
  taken: ReadonlySet<string>,
  bank: { name: string; ownCurrency: boolean },
): string | null {
  const free = chart.filter(
    (account) =>
      account.is_active &&
      account.account_type.toUpperCase() === "ASSET" &&
      !taken.has(account.id),
  );
  const named = free.find(
    (account) =>
      account.account_name.trim().toLowerCase() ===
      bank.name.trim().toLowerCase(),
  );
  // Another currency never shares the business's own bank account.
  const general = bank.ownCurrency
    ? free.find((account) =>
        /^(bank|bank accounts?|cash at bank|current account)$/i.test(
          account.account_name.trim(),
        ),
      )
    : undefined;
  return (named ?? general)?.id ?? null;
}

/** Finds the ledger account for a bank, or adds one named after it. */
export async function placeFor(
  bank: { name: string; currency: string },
  bookId: string,
): Promise<string> {
  const [chart, all, profile] = await Promise.all([
    listBookAccounts(bookId),
    banks(),
    getEntityProfile(),
  ]);
  const taken = new Set(
    all.flatMap((row) =>
      [row.ledger_account_id, row.clearing_account_id].filter(
        (id): id is string => id !== null,
      ),
    ),
  );
  const found = freePlace(chart, taken, {
    name: bank.name,
    ownCurrency: bank.currency === profile?.functional_currency,
  });
  if (found) return found;
  const number = nextNumber(chart);
  await runCommand(
    "core.accounts.upsert",
    {
      account_number: number,
      account_name: bank.name.trim(),
      account_type: "Asset",
      is_active: true,
    },
    attemptKey("bank-ledger-account"),
    bookId,
  );
  const made = (await listBookAccounts(bookId)).find(
    (account) => account.account_number === number,
  );
  if (!made)
    throw new CommandRefused(
      "The bank account could not be set up. Try again.",
    );
  return made.id;
}

/** The place of a bank account that is open already, given one if it has none. */
export async function bankPlace(
  bankAccountId: string,
  bookId: string,
): Promise<string> {
  const row = (await banks()).find((b) => b.bank_account_id === bankAccountId);
  if (!row) throw new CommandRefused("That bank account is no longer there.");
  const has = placeOf(row);
  if (has) return has;
  const place = await placeFor(
    { name: row.display_name, currency: row.currency },
    bookId,
  );
  const change: JsonRecord = {
    bank_account_id: bankAccountId,
    expected_version: row.row_version,
    ledger_account_id: place,
  };
  await runCommand(
    "banking.account.update",
    change,
    attemptKey("banking.account.update"),
    bookId,
  );
  return place;
}
