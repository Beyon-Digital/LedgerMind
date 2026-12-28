//! Every bank account has a ledger account behind it, without anyone being
//! asked: nothing on its statement can be filed or linked otherwise.

import { bankPlace, freePlace, nextNumber } from "../src/lib/bank-place";
import type { BookAccount } from "../src/lib/finance";
import { StandIn, page, receipt } from "../test-support/stand-in";

const account = (
  id: string,
  account_number: string,
  account_name: string,
  account_type = "ASSET",
): BookAccount => ({
  id,
  account_number,
  account_name,
  account_type,
  is_active: true,
  balance: "0.0000",
});
const chart = [
  account("cash", "1000", "Cash"),
  account("bank", "1200", "Bank"),
  account("stock", "1201", "Stock"),
  account("fees", "6400", "Bank charges", "EXPENSE"),
];

describe("which ledger account a bank gets", () => {
  it("is the business's own Bank the first time, and one of its own after", () => {
    const bank = { name: "Example Savings", ownCurrency: true };
    expect(freePlace(chart, new Set(), bank)).toBe("bank");
    expect(freePlace(chart, new Set(["bank"]), bank)).toBeNull();
    expect(
      freePlace(chart, new Set(), { ...bank, ownCurrency: false }),
    ).toBeNull();
    // One made before a lost answer is found again, not made twice.
    const made = [...chart, account("own", "1202", "Example savings")];
    expect(freePlace(made, new Set(["bank"]), bank)).toBe("own");
  });

  it("never takes a number that is in use", () => {
    expect(nextNumber(chart)).toBe("1202");
    expect(nextNumber([])).toBe("1200");
  });
});

describe("a bank account opened without one", () => {
  const server = new StandIn();
  const row = {
    bank_account_id: "b1",
    display_name: "Example Savings",
    currency: "INR",
    posting_role: "LEDGER",
    ledger_account_id: null as string | null,
    clearing_account_id: null,
    row_version: 1,
  };
  beforeEach(() => {
    server.sent = [];
    server.answer = () => receipt("SUCCEEDED", { result: {} });
    server.reads = {
      "banking/list_accounts": page([row]),
      "core/accounts": page(chart),
      "context/get_entity_profile": { functional_currency: "INR" },
    };
    server.start();
  });
  afterEach(() => server.stop());

  it("is connected at the version seen", async () => {
    await expect(bankPlace("b1", "book-1")).resolves.toBe("bank");
    expect(server.sent).toHaveLength(1);
    expect(server.sent[0]).toMatchObject({
      operation: "banking.account.update",
      payload: {
        bank_account_id: "b1",
        expected_version: 1,
        ledger_account_id: "bank",
      },
    });
  });

  it("is left alone when it has one", async () => {
    server.reads["banking/list_accounts"] = page([
      { ...row, ledger_account_id: "mine" },
    ]);
    await expect(bankPlace("b1", "book-1")).resolves.toBe("mine");
    expect(server.sent).toHaveLength(0);
  });
});
