import { expect, it } from "vitest";

import { ApiError } from "./errors";
import {
  loadPayingAccounts,
  payingAccounts,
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
