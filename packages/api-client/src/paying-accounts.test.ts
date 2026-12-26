import { expect, it } from "vitest";

import { ApiError } from "./errors";
import {
  loadPayingAccounts,
  payingAccounts,
  uncountedAccounts,
  type OwnBankAccount,
  type PayingAccount,
} from "./paying-accounts";

const bank = (over: Partial<OwnBankAccount> = {}): OwnBankAccount => ({
  bank_account_id: "bank-1",
  display_name: "Everyday account",
  currency: "INR",
  posting_role: "LEDGER",
  ledger_account_id: "ledger-1",
  clearing_account_id: null,
  status: "ACTIVE",
  ...over,
});
const declared: PayingAccount = {
  cash_account_id: "cash-1",
  cash_key: "Operating bank",
  account_id: "ledger-1",
  bank_account_id: null,
  role: "OPERATING",
  currency: "INR",
  restricted_amount: "0.0000",
  status: "ACTIVE",
};

it("pays from the workspace's bank accounts when no cash account was declared", () => {
  expect(payingAccounts([], [bank()])).toMatchObject([
    {
      cash_key: "Everyday account",
      account_id: "ledger-1",
      bank_account_id: "bank-1",
    },
  ]);
});

it("lists an account once, and leaves out one that cannot pay", () => {
  expect(
    payingAccounts(
      [declared],
      [
        bank(),
        bank({
          bank_account_id: "closed",
          ledger_account_id: "l-2",
          status: "CLOSED",
        }),
        bank({ bank_account_id: "unlinked", ledger_account_id: null }),
        bank({
          bank_account_id: "clears",
          posting_role: "CLEARING",
          ledger_account_id: "l-3",
          clearing_account_id: "clearing-3",
        }),
      ],
    ).map((account) => account.account_id),
  ).toEqual(["ledger-1", "clearing-3"]);
});

it("still offers the bank accounts to someone who may not read the declared ones", async () => {
  const refused = (status: number) =>
    Promise.reject(
      new ApiError(status, status === 403 ? "forbidden" : "server", "no"),
    );
  await expect(
    loadPayingAccounts(refused(403), Promise.resolve({ items: [bank()] })),
  ).resolves.toHaveLength(1);
  await expect(
    loadPayingAccounts(refused(500), Promise.resolve({ items: [bank()] })),
  ).rejects.toThrow("no");
});

it("still pays from a bank account that is no longer counted as cash", () => {
  expect(
    payingAccounts([{ ...declared, status: "SUSPENDED" }], [bank()]),
  ).toMatchObject([{ cash_key: "Everyday account", status: "ACTIVE" }]);
});

it("offers the open bank accounts that no forecast counts yet", () => {
  const offered = (list: PayingAccount[], banks: OwnBankAccount[]) =>
    uncountedAccounts(list, banks).map((a) => [a.bank_account_id, a.cash_key]);
  const second = bank({ bank_account_id: "bank-2", ledger_account_id: "l-2" });

  expect(offered([declared], [bank(), second])).toEqual([
    ["bank-2", "Everyday account"],
  ]);
  // Two of one name must not replace each other.
  expect(offered([], [bank(), second])).toEqual([
    ["bank-1", "Everyday account"],
    ["bank-2", "Everyday account (2)"],
  ]);
  // One that stopped being counted comes back under its own key.
  const stopped = {
    ...declared,
    bank_account_id: "bank-1",
    status: "SUSPENDED",
  };
  expect(offered([stopped], [bank()])).toEqual([["bank-1", "Operating bank"]]);
  // Not twice for one ledger account, and never one that is closed.
  expect(
    offered(
      [],
      [
        bank(),
        bank({ bank_account_id: "twin" }),
        { ...second, status: "CLOSED" },
      ],
    ),
  ).toEqual([["bank-1", "Everyday account"]]);
  const long = uncountedAccounts([], [bank({ display_name: "x".repeat(80) })]);
  expect(long[0]?.cash_key).toHaveLength(63);
});
