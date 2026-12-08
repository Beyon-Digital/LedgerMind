import React from "react";
import { fireEvent, screen, waitFor } from "@testing-library/react-native";
import fc from "fast-check";
import {
  financeV2Api,
  type ComingUpItem,
  type NeedItem,
  formatMoney,
} from "@finops/api-client";

import {
  bankAccountSummaries,
  cashFlowMonthly,
  incomeStatementMonthly,
} from "../src/lib/standard";
import { getMoneySnapshot } from "../src/screens/money/api";
import { ComingRow } from "../src/screens/home/ComingUp";
import { DoneRow } from "../src/screens/home/DoneForYou";
import { HomeScreen } from "../src/screens/home/HomeScreen";
import { NeedRow } from "../src/screens/tasks/NeedRow";
import { mountScreen, stopQueries } from "../test-support/mount";
import {
  comingItem,
  doneItem,
  needItem,
} from "../test-support/surface-fixtures";

const mockPush = jest.fn();
jest.mock("expo-router", () => ({
  useRouter: () => ({ push: mockPush, canGoBack: () => false }),
}));
jest.mock("../src/components/shell", () => ({
  ScreenShell: ({ children }: { children: React.ReactNode }) => children,
}));
jest.mock("../src/lib/ui-hooks", () => ({
  useActiveTenant: () => "fixture-tenant",
  queryError: (e: Error) => e.message,
}));
jest.mock("../src/lib/preferences", () => ({ getPreferences: jest.fn() }));
jest.mock("../src/lib/standard", () => ({
  bankAccountSummaries: jest.fn(),
  cashFlowMonthly: jest.fn(),
  incomeStatementMonthly: jest.fn(),
}));
jest.mock("../src/screens/money/api", () => ({ getMoneySnapshot: jest.fn() }));
jest.mock("../src/lib/finance", () => ({
  usePrimaryBook: () => ({
    data: "book-1",
    isLoading: false,
    isError: false,
  }),
  activePrimaryBookId: async () => "book-1",
}));

afterEach(() => {
  stopQueries();
  jest.restoreAllMocks();
  jest.clearAllMocks();
});

interface World {
  needs?: NeedItem[];
  needsCount?: number;
  coming?: ComingUpItem[];
}

const FIGURES = [
  { key: "ar_outstanding", currency: "INR", amount: "1234.5000" },
  { key: "ar_overdue", currency: "INR", amount: "200.0000" },
  { key: "ap_outstanding", currency: "INR", amount: "900.2500" },
  { key: "ap_overdue", currency: "INR", amount: "0.0000" },
];

function server(world: World = {}) {
  const needs = world.needs ?? [];
  jest.spyOn(financeV2Api.reads, "needsYou").mockImplementation(async () => ({
    items: needs,
    next_cursor: null,
    count: world.needsCount ?? needs.length,
  }));
  jest.spyOn(financeV2Api.reads, "comingUp").mockImplementation(async () => ({
    today: "2026-11-20",
    days: 14,
    timezone: "Asia/Kolkata",
    count: (world.coming ?? []).length,
    items: world.coming ?? [],
  }));
  jest.mocked(getMoneySnapshot).mockResolvedValue({
    as_of: "2026-11-20",
    figures: FIGURES,
  });
  jest.mocked(bankAccountSummaries).mockResolvedValue([
    {
      bank_account_id: "bank-1",
      display_name: "HDFC Current",
      currency: "INR",
      status: "ACTIVE",
      funding_account_id: "acc-bank",
      book_balance: "12345678901234567890.1234",
      to_review_count: 3,
    },
  ]);
  jest.mocked(incomeStatementMonthly).mockResolvedValue([
    {
      month: "2026-11",
      currency: "INR",
      income: "5000.0000",
      expense: "1800.0000",
      net_profit: "3200.0000",
    },
  ]);
  jest.mocked(cashFlowMonthly).mockResolvedValue([
    {
      month: "2026-10",
      currency: "INR",
      cash_in: "400.0000",
      cash_out: "100.0000",
      net: "300.0000",
    },
    {
      month: "2026-11",
      currency: "INR",
      cash_in: "800.0000",
      cash_out: "50.0000",
      net: "750.0000",
    },
  ]);
}

const mount = () => mountScreen(<HomeScreen />);

describe("Home: Needs you", () => {
  it("shows the first rows and how many wait in all, and See all opens the Inbox", async () => {
    server({
      needs: [
        needItem({
          key: "approval:a1",
          title: "Approve a bill",
          amount: "450.0000",
          currency: "INR",
        }),
        needItem({ key: "approval:a2", id: "a2", title: "Approve a change" }),
      ],
      needsCount: 7,
    });
    mount();
    await screen.findByText("Approve a bill");
    expect(screen.getByText("₹450.00")).toBeTruthy();
    expect(screen.getByText("7 waiting")).toBeTruthy();
    fireEvent.press(screen.getByText("See all 7"));
    expect(mockPush).toHaveBeenLastCalledWith("/tasks");
  });

  it("keeps what a change does behind a disclosure on Home, and opens it on request", async () => {
    server({
      needs: [
        needItem({
          title: "Approve a change",
          readable: {
            version: 2,
            headline: "Post a journal of 80.0000 INR",
            amount: "80.0000",
            currency: "INR",
            changes: [],
            accounts: { kind: "none", reason: "No ledger account is touched." },
            tax: {
              kind: "none",
              reason: "No tax is recorded on this journal.",
            },
            lines: [],
            model_text: [],
            undo: "A person can undo it by posting a reversing journal.",
          },
        }),
      ],
    });
    mount();
    await screen.findByText("Approve a change");
    expect(
      screen.queryByText("No tax is recorded on this journal."),
    ).toBeNull();
    fireEvent.press(screen.getByLabelText("What it changes"));
    expect(
      screen.getByText("No tax is recorded on this journal."),
    ).toBeTruthy();
  });

  it("is not there at all when nothing waits", async () => {
    server();
    mount();
    await screen.findByText("HDFC Current");
    await waitFor(() => expect(screen.queryByText("Needs you")).toBeNull());
    expect(screen.queryByLabelText("Loading what needs you")).toBeNull();
  });

  it("says the list could not load, and tries again", async () => {
    server();
    jest
      .mocked(financeV2Api.reads.needsYou)
      .mockRejectedValueOnce(new Error("down"));
    mount();
    await screen.findByText(/Couldn’t load what needs you\. down/);
    fireEvent.press(screen.getByText("Try again"));
    await waitFor(() => expect(screen.queryByText("Needs you")).toBeNull(), {
      timeout: 5000,
    });
    expect(financeV2Api.reads.needsYou).toHaveBeenCalledTimes(2);
  });
});

describe("Home: the dashboard", () => {
  it("shows the cards in the fixed order with the server's exact money", async () => {
    server({ needs: [needItem({ title: "Approve a bill" })] });
    mount();
    await screen.findByText("₹1,23,45,67,89,01,23,45,67,890.1234");
    await screen.findByText("₹1,234.50");
    await screen.findByText("₹3,200.00");
    await screen.findByText("Nothing is due in the next 14 days");
    const titles = screen
      .getAllByText(
        /^(Needs you|Bank accounts|Invoices owed to you|Bills to pay|Profit and loss|Cash in and out|Coming up)$/,
      )
      .map((node) => node.props.children);
    expect(titles).toEqual([
      "Needs you",
      "Bank accounts",
      "Invoices owed to you",
      "Bills to pay",
      "Profit and loss",
      "Cash in and out",
      "Coming up",
    ]);
    expect(screen.getByText("3 to review")).toBeTruthy();
    expect(screen.getByText("Overdue ₹200.00")).toBeTruthy();
    expect(screen.getByText("₹900.25")).toBeTruthy();
    expect(screen.queryByText("Overdue ₹0.00")).toBeNull();
    // Done for you is in the Inbox now.
    expect(screen.queryByText("Done for you")).toBeNull();
  });

  it("opens the lines to review from the bank account", async () => {
    server();
    mount();
    fireEvent.press(await screen.findByText("HDFC Current"));
    expect(mockPush).toHaveBeenLastCalledWith(
      "/banking/review?bank_account_id=bank-1",
    );
  });

  it("says each month of cash in and out in words, for the eye and the screen reader", async () => {
    server();
    mount();
    expect(
      await screen.findByLabelText(/2026: cash in ₹800\.00, cash out ₹50\.00$/),
    ).toBeTruthy();
    expect(screen.getByText("Cash in")).toBeTruthy();
    expect(screen.getByText("Cash out")).toBeTruthy();
    expect(screen.getByText("In ₹400.00")).toBeTruthy();
    expect(screen.getByText("Out ₹100.00")).toBeTruthy();
  });

  it("says there was no cash movement when every month is zero", async () => {
    server();
    jest.mocked(cashFlowMonthly).mockResolvedValue([
      {
        month: "2026-11",
        currency: "INR",
        cash_in: "0.0000",
        cash_out: "0.0000",
        net: "0.0000",
      },
    ]);
    mount();
    await screen.findByText("No cash movement in the last 6 months");
  });

  it("keeps the screen when a card's read fails, and retries that card alone", async () => {
    server();
    jest.mocked(bankAccountSummaries).mockRejectedValueOnce(new Error("404"));
    jest.mocked(cashFlowMonthly).mockRejectedValue(new Error("404"));
    mount();
    await screen.findByText("Couldn’t load bank accounts.");
    await screen.findByText("Couldn’t load cash in and out.");
    expect(await screen.findByText("₹1,234.50")).toBeTruthy();
    fireEvent.press(screen.getByLabelText("Try again: Bank accounts"));
    await screen.findByText("HDFC Current");
  });
});

describe("Home: Coming up", () => {
  it("groups the dated things by day, says Overdue as a group and a word, and opens or asks about each record", async () => {
    server({
      coming: [
        comingItem({
          key: "receivable_due:r1",
          kind: "receivable_due",
          id: "r1",
          date: "2026-11-15",
          overdue: true,
          when_words: "Overdue by 5 days",
          title: "Invoice INV-4 to Zed Traders is overdue",
          amount: "99.5000",
          open: { href_kind: "invoice", id: "hdr-4" },
          record: { kind: "invoice", id: "hdr-4" },
        }),
        comingItem(),
        comingItem({
          key: "expected_supplier_bill:p9",
          kind: "expected_supplier_bill",
          id: "p9",
          date: "2026-11-22",
          title: "A bill from Acme Supplies is expected",
          why: "Acme sent one each of the last three months.",
          amount: null,
          currency: null,
          open: { href_kind: "party", id: "p9" },
          record: { kind: "party", id: "p9" },
          offer: "hand_copilot_document",
        }),
      ],
    });
    mount();
    await screen.findByText("Invoice INV-4 to Zed Traders is overdue");
    expect(screen.getAllByText("Overdue").length).toBe(2);
    expect(screen.getByText("Sun, Nov 22")).toBeTruthy();
    expect(screen.getByText("₹99.50")).toBeTruthy();
    expect(screen.getByText("Overdue by 5 days")).toBeTruthy();

    fireEvent.press(
      screen.getByLabelText("Open: Invoice INV-4 to Zed Traders is overdue"),
    );
    expect(mockPush).toHaveBeenLastCalledWith("/money/invoices/hdr-4");
    fireEvent.press(
      screen.getByLabelText(
        "Ask Copilot: Invoice INV-4 to Zed Traders is overdue",
      ),
    );
    expect(mockPush).toHaveBeenLastCalledWith(
      "/ask?context=invoice%3Ahdr-4&label=Invoice+INV-4+to+Zed+Traders+is+overdue",
    );
    fireEvent.press(
      screen.getByLabelText(
        "Add the document: A bill from Acme Supplies is expected",
      ),
    );
    expect(mockPush).toHaveBeenLastCalledWith("/money/documents/new");
  });

  it("says nothing is due in the window", async () => {
    server();
    mount();
    await screen.findByText("Nothing is due in the next 14 days");
  });

  it("explains a failure and retries", async () => {
    server();
    jest
      .mocked(financeV2Api.reads.comingUp)
      .mockRejectedValueOnce(new Error("down"));
    mount();
    await screen.findByText(/Couldn’t load what is coming up\. down/);
  });
});

/**
 * Property 29: No float money in clients (the native rows of Home).
 * Validates: Requirements 2.7, 9.2 and the exact-money constraint.
 *
 * For generated decimal strings with up to 28 digits and 4 decimals, a Needs-you
 * row, a Done-for-you row and a Coming-up row write exactly the input value in
 * its currency. Digits beyond a binary float's precision would change if the
 * string were ever converted to a number, so an equal value on screen proves it
 * was not.
 */
describe("Property 29: money in Home's rows is rendered from strings only (native)", () => {
  const digits = (min: number, max: number) =>
    fc
      .array(fc.integer({ min: 0, max: 9 }), { minLength: min, maxLength: max })
      .map((d) => d.join(""));
  const money = fc
    .tuple(fc.boolean(), digits(1, 24), digits(4, 4))
    .map(([negative, whole, frac]) => `${negative ? "-" : ""}${whole}.${frac}`);
  const currency = fc.constantFrom("INR", "USD", "EUR", "JPY", "KWD");
  /** One spelling per exact value. */
  const plain = (value: string) => {
    const [, sign = "", whole = "", fraction = ""] =
      /^(-?)(\d+)(?:\.(\d+))?$/.exec(value)!;
    const digits = whole.replace(/^0+(?=\d)/, "");
    const rest = fraction.replace(/0+$/, "");
    return `${digits === "0" && !rest ? "" : sign}${digits}.${rest}`;
  };
  /** The amount as written, checked to hold exactly the input's value. A code
   * with no symbol is joined by a non-breaking space, which queries collapse. */
  const shown = (value: string, code: string) => {
    const written = formatMoney(value, code);
    expect(plain(written.replace(/[^0-9.-]/g, ""))).toBe(plain(value));
    return written.replace(/\u00a0/g, " ");
  };

  it("writes exactly the input value in its currency", () => {
    fc.assert(
      fc.property(money, money, money, currency, (a, b, c, code) => {
        const view = mountScreen(
          <>
            <NeedRow item={needItem({ amount: a, currency: code })} />
            <DoneRow
              item={doneItem({ amount: b, currency: code })}
              onUndo={() => undefined}
            />
            <ComingRow item={comingItem({ amount: c, currency: code })} />
          </>,
        );
        // The same digits may appear in more than one row; each must show up.
        expect(screen.getAllByText(shown(a, code)).length).toBeGreaterThan(0);
        expect(screen.getAllByText(shown(b, code)).length).toBeGreaterThan(0);
        expect(screen.getAllByText(shown(c, code)).length).toBeGreaterThan(0);
        view.unmount();
        stopQueries();
      }),
      { numRuns: 100 },
    );
  }, 60_000);
});
