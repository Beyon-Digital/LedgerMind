import React from "react";
import { fireEvent, screen } from "@testing-library/react-native";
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
  statusTotals,
} from "../src/lib/standard";
import { ComingRow } from "../src/screens/home/ComingUp";
import { DoneRow } from "../src/screens/home/DoneForYou";
import { HomeScreen } from "../src/screens/home/HomeScreen";
import { TodayScreen } from "../src/screens/home/TodayScreen";
import { NeedRow } from "../src/screens/tasks/NeedRow";
import { mountScreen, stopQueries } from "../test-support/mount";
import {
  comingItem,
  doneItem,
  needItem,
} from "../test-support/surface-fixtures";

const mockPush = jest.fn();
jest.mock("expo-router", () => ({
  useRouter: () => ({
    push: mockPush,
    back: jest.fn(),
    canGoBack: () => false,
  }),
}));
jest.mock("../src/components/shell", () => {
  const { Pressable } = jest.requireActual("react-native");
  return {
    // The header's actions, as buttons above the page.
    ScreenShell: ({
      children,
      headerAction,
    }: {
      children: React.ReactNode;
      headerAction?: { label: string; onPress: () => void };
    }) => (
      <>
        {headerAction ? (
          <Pressable
            accessibilityRole="button"
            accessibilityLabel={headerAction.label}
            onPress={headerAction.onPress}
          />
        ) : null}
        {children}
      </>
    ),
  };
});
jest.mock("../src/lib/ui-hooks", () => ({
  useActiveTenant: () => "fixture-tenant",
  queryError: (e: Error) => e.message,
}));
jest.mock("../src/lib/preferences", () => ({ getPreferences: jest.fn() }));
jest.mock("../src/lib/standard", () => ({
  bankAccountSummaries: jest.fn(),
  cashFlowMonthly: jest.fn(),
  incomeStatementMonthly: jest.fn(),
  statusTotals: jest.fn(),
}));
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

const TOTALS = {
  INVOICE: [
    {
      currency: "INR",
      bucket: "OVERDUE" as const,
      count: 2,
      total: "200.0000",
    },
    {
      currency: "INR",
      bucket: "AWAITING_PAYMENT" as const,
      count: 1,
      total: "1234.5000",
    },
  ],
  BILL: [
    {
      currency: "INR",
      bucket: "AWAITING_PAYMENT" as const,
      count: 1,
      total: "900.2500",
    },
  ],
};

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
  jest.mocked(statusTotals).mockImplementation(async (kind) => TOTALS[kind]);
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

describe("Today", () => {
  const open = () => mountScreen(<TodayScreen />);

  it("is a button in Home's header, not a card on the page", async () => {
    server({ needs: [needItem()], needsCount: 3 });
    mount();
    fireEvent.press(
      await screen.findByLabelText("Today: 1 of 4 done, 0 day streak"),
    );
    expect(mockPush).toHaveBeenLastCalledWith("/today");
    expect(screen.queryByLabelText(/^Inbox:/)).toBeNull();
  });

  it("lists every check, and each opens where it is done", async () => {
    server({ needs: [needItem()], needsCount: 3 });
    open();
    fireEvent.press(await screen.findByLabelText("Inbox: 3 to decide"));
    expect(mockPush).toHaveBeenLastCalledWith("/tasks");
    expect(screen.getByLabelText("Bank: 3 to review")).toBeTruthy();
    fireEvent.press(screen.getByLabelText("To collect: 2 overdue"));
    expect(mockPush).toHaveBeenLastCalledWith("/money/incoming");
    expect(screen.getByLabelText("To pay: All clear")).toBeTruthy();
    expect(screen.getByLabelText("Today: 1 of 4 done")).toBeTruthy();
  });

  it("closes the ring and starts a streak once everything is done", async () => {
    server();
    jest.mocked(bankAccountSummaries).mockResolvedValue([
      {
        bank_account_id: "bank-1",
        display_name: "HDFC Current",
        currency: "INR",
        status: "ACTIVE",
        funding_account_id: "acc-bank",
        book_balance: "10.0000",
        to_review_count: 0,
      },
    ]);
    jest.mocked(statusTotals).mockResolvedValue([]);
    open();
    expect(await screen.findByLabelText("Today: 4 of 4 done")).toBeTruthy();
    expect(await screen.findByLabelText("1 day streak")).toBeTruthy();
    expect(screen.getAllByLabelText(/: all clear$/)).toHaveLength(1);
  });

  it("never counts a read that failed as done, and offers it again", async () => {
    server();
    jest.mocked(statusTotals).mockRejectedValue(new Error("404"));
    open();
    expect(await screen.findByLabelText("Try again: Today")).toBeTruthy();
    expect(screen.queryByLabelText("Today: 4 of 4 done")).toBeNull();
    expect(screen.queryByLabelText(/^To collect/)).toBeNull();
  });
});

describe("Home: the dashboard", () => {
  it("shows four tiles with the server's exact money, then cash and coming up", async () => {
    server();
    mount();
    await screen.findByLabelText(
      "In the bank, ₹1,23,45,67,89,01,23,45,67,890.1234, 3 to sort",
    );
    await screen.findByLabelText("Profit, ₹3,200.00, This month");
    // Owed in all: overdue plus not yet due.
    await screen.findByLabelText("Owed to you, ₹1,434.50, ₹200.00 overdue");
    await screen.findByLabelText("To pay, ₹900.25, None overdue");
    await screen.findByText("Nothing is due in the next 14 days");
    const titles = screen
      .getAllByText(
        /^(In the bank|Profit|Owed to you|To pay|Cash in and out|Coming up)$/,
      )
      .map((node) => node.props.children);
    expect(titles).toEqual([
      "In the bank",
      "Profit",
      "Owed to you",
      "To pay",
      "Cash in and out",
      "Coming up",
    ]);
    // Done for you is in the Inbox now.
    expect(screen.queryByText("Done for you")).toBeNull();
  });

  it("opens the lines to review from the bank tile", async () => {
    server();
    mount();
    fireEvent.press(await screen.findByLabelText(/^In the bank, ₹/));
    expect(mockPush).toHaveBeenLastCalledWith("/banking/review");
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

  it("keeps the screen when a read fails, and retries that tile alone", async () => {
    server();
    jest.mocked(bankAccountSummaries).mockRejectedValueOnce(new Error("404"));
    jest.mocked(cashFlowMonthly).mockRejectedValue(new Error("404"));
    mount();
    await screen.findByText("Couldn’t load cash in and out.");
    expect(
      await screen.findByLabelText("Profit, ₹3,200.00, This month"),
    ).toBeTruthy();
    fireEvent.press(screen.getByLabelText(/^In the bank, —, Couldn’t load/));
    await screen.findByLabelText(/^In the bank, ₹/);
  });
});

describe("Home: what to do next", () => {
  const nothing = () => {
    server();
    jest.mocked(bankAccountSummaries).mockResolvedValue([]);
    jest.mocked(statusTotals).mockResolvedValue([]);
    jest.mocked(incomeStatementMonthly).mockResolvedValue([]);
    jest.mocked(cashFlowMonthly).mockResolvedValue([]);
  };

  it("is one card above the figures, with the server's number and one button", async () => {
    server({ needs: [needItem()], needsCount: 3 });
    mount();
    expect(await screen.findByText("3 payments to sort")).toBeTruthy();
    expect(screen.queryByText("3 things need you")).toBeNull();
    fireEvent.press(screen.getByRole("button", { name: "Sort payments" }));
    expect(mockPush).toHaveBeenLastCalledWith("/banking/review");
  });

  it("starts a new business with its bank statement, and leaves out what has nothing to show", async () => {
    nothing();
    mount();
    expect(await screen.findByText("Add a bank statement")).toBeTruthy();
    expect(screen.getByText("PDF, photo, Excel or CSV")).toBeTruthy();
    fireEvent.press(screen.getByRole("button", { name: "Choose a file" }));
    expect(mockPush).toHaveBeenLastCalledWith("/banking/import");
    // The figures are still there, below the card.
    await screen.findByLabelText("In the bank, No accounts, Add your bank");
    expect(screen.queryByText("Cash in and out")).toBeNull();
    expect(screen.queryByText("Coming up")).toBeNull();
  });

  it("shows a new business what is coming up as soon as there is something", async () => {
    nothing();
    jest.mocked(financeV2Api.reads.comingUp).mockResolvedValue({
      today: "2026-11-20",
      days: 14,
      timezone: "Asia/Kolkata",
      count: 1,
      items: [comingItem()],
    });
    mount();
    expect(await screen.findByText("Coming up")).toBeTruthy();
  });

  it("shows an outline, never a guess, until the reads answer", () => {
    server();
    jest
      .mocked(bankAccountSummaries)
      .mockReturnValue(new Promise(() => undefined));
    mount();
    expect(screen.getByLabelText("Loading what to do next")).toBeTruthy();
    expect(screen.queryByText(/to sort$/)).toBeNull();
    expect(screen.queryByText("Add a bank statement")).toBeNull();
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
