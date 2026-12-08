import { useCallback } from "react";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { dayKey, resetClientEnvironment } from "@finops/api-client";

import {
  CopilotContextProvider,
  useCopilotOpener,
  useCopilotRecordChip,
  type CopilotRequest,
} from "../../app/copilot-context";
import { clearWorkspace } from "../../lib/active-workspace";
import { displayMoney } from "../../lib/finance";
import { comingItem, doneItem, install, makeWorld, needItem, type World } from "./surfaceWorld";
import { HomePage } from "./HomePage";
import { streakKey } from "./streak";

let client: QueryClient;

/** Records what Copilot was asked to open, and what its chip then names. */
function Probe({ onRequest }: { onRequest: (request: CopilotRequest) => void }): React.JSX.Element {
  useCopilotOpener(useCallback((request) => onRequest(request), [onRequest]));
  const chip = useCopilotRecordChip().record;
  return <p data-testid="chip">{chip ? `${chip.kind}:${chip.id}` : "none"}</p>;
}

function renderHome(
  world: World,
  options: { onRequest?: (request: CopilotRequest) => void } = {},
): void {
  install(world);
  client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  render(
    <QueryClientProvider client={client}>
      <CopilotContextProvider>
        {options.onRequest ? <Probe onRequest={options.onRequest} /> : null}
        <HomePage />
      </CopilotContextProvider>
    </QueryClientProvider>,
  );
}

beforeEach(() => {
  window.history.replaceState({}, "", "/app/home");
});
afterEach(() => {
  cleanup();
  client?.clear();
  clearWorkspace();
  resetClientEnvironment();
  vi.restoreAllMocks();
});

const section = (name: string) => screen.getByRole("region", { name });

const cashMonth = (month: string, cash_in: string, cash_out: string, net: string) => ({
  month,
  currency: "INR",
  cash_in,
  cash_out,
  net,
});

const total = (currency: string, bucket: string, count: number, sum: string) => ({
  currency,
  bucket,
  count,
  total: sum,
});

const incomeMonth = (month: string, net_profit: string) => ({
  month,
  currency: "INR",
  income: "100.0000",
  expense: "50.0000",
  net_profit,
});

const BOOKS = {
  accounts: [
    {
      bank_account_id: "bank-1",
      display_name: "Current account",
      currency: "INR",
      status: "ACTIVE",
      funding_account_id: "ledger-1",
      book_balance: "999999999999999999999999.9999",
      to_review_count: 3,
    },
  ],
  invoices: [
    total("INR", "OVERDUE", 2, "0.0001"),
    total("INR", "AWAITING_PAYMENT", 1, "999999999999999.9999"),
    total("USD", "DRAFT", 1, "10.5000"),
    total("USD", "PAID", 4, "77.0000"),
  ],
  bills: [total("INR", "AWAITING_PAYMENT", 3, "12500.1250")],
  income: [incomeMonth("2026-10", "250.0000"), incomeMonth("2026-11", "-12500.1250")],
  cash: [
    cashMonth("2026-10", "5.0000", "1.0000", "4.0000"),
    cashMonth("2026-11", "99999999999999999999.1234", "2.5000", "99999999999999999996.6234"),
  ],
};

describe("Home cards", () => {
  it("shows each card's amounts as the server's text, per currency", async () => {
    renderHome(makeWorld(BOOKS));
    const bank = section("Bank accounts");
    expect(
      await within(bank).findByText("₹9,99,99,99,99,99,99,99,99,99,99,999.9999"),
    ).toBeVisible();
    expect(within(bank).getByRole("link", { name: "3 to review" })).toHaveAttribute(
      "href",
      "/app/money/bank/review?account=bank-1",
    );
    const owed = section("Money owed to you");
    expect(await within(owed).findByText("₹99,99,99,99,99,99,999.9999")).toBeVisible();
    expect(within(owed).getByText("$10.50")).toBeVisible();
    expect(within(owed).getByText("₹0.0001")).toBeVisible();
    // Owed in all, per currency, added exactly past fifteen digits.
    expect(within(owed).getByText("₹1,00,00,00,00,00,00,000.00")).toBeVisible();
    // Paid documents are not owed.
    expect(within(owed).queryByText("$77.00")).not.toBeInTheDocument();
    expect(within(owed).getByRole("link", { name: /^Overdue/ })).toHaveAttribute(
      "href",
      "/app/money/incoming?status=OVERDUE",
    );
    expect(within(owed).getByRole("link", { name: /^Not due yet/ })).toBeVisible();
    expect(within(owed).getByRole("link", { name: "Money owed to you" })).toHaveAttribute(
      "href",
      "/app/money/incoming",
    );
    expect(within(owed).getByRole("link", { name: "New invoice" })).toHaveAttribute(
      "href",
      "/app/money/invoices/new",
    );
    const bills = section("Bills to pay");
    // The one bill part, and the same figure again as the total owed.
    expect((await within(bills).findAllByText("₹12,500.125")).length).toBeGreaterThan(0);
    expect(within(bills).getByRole("link", { name: "New bill" })).toBeVisible();
    expect(screen.queryByRole("link", { name: /^View |^See all|^Reports$/ })).toBeNull();
  });

  it("hangs a loss below the zero line, says loss, and marks only this month's label", async () => {
    renderHome(makeWorld(BOOKS));
    const profit = section("Profit this month");
    expect(await within(profit).findByText("Net loss")).toBeVisible();
    expect(within(profit).getByText("-₹12,500.125")).toBeVisible();
    const chart = within(profit).getByRole("list", { name: "Net profit by month, INR" });
    const [october, november] = within(chart).getAllByRole("listitem");
    expect(october).toHaveTextContent("Oct 2026: net profit ₹250.00");
    expect(november).toHaveTextContent("Nov 2026: net loss -₹12,500.125");
    expect(within(november!).getByText("loss")).toBeVisible();
    expect(within(october!).queryByText("loss")).toBeNull();
    const zero = (item: HTMLElement) => item.querySelector<HTMLElement>(".lm-profit-zero")!;
    const bar = (item: HTMLElement) => item.querySelector<HTMLElement>("[data-sign]")!;
    // The loss starts at the zero line and goes down; the profit ends on it.
    expect(bar(november!)).toHaveAttribute("data-sign", "loss");
    expect(bar(november!).style.top).toBe(zero(november!).style.top);
    expect(bar(october!)).toHaveAttribute("data-sign", "profit");
    expect(bar(october!).style.top).toBe("");
    expect(parseFloat(bar(october!).style.bottom)).toBeCloseTo(
      100 - parseFloat(zero(october!).style.top),
    );
    // 250 against 12,500.125: the picture keeps that proportion.
    expect(parseFloat(bar(october!).style.height)).toBeLessThan(
      parseFloat(bar(november!).style.height) / 40,
    );
    expect(within(november!).getByText("Nov")).toHaveClass("font-semibold");
    expect(within(october!).getByText("Oct")).not.toHaveClass("font-semibold");
  });

  it("keeps a failed card to itself, with a retry", async () => {
    const world = makeWorld({ ...BOOKS, fail: new Set(["banks"]) });
    renderHome(world);
    const bank = section("Bank accounts");
    expect(await within(bank).findByRole("alert")).toHaveTextContent("Couldn’t load bank accounts");
    expect((await within(section("Bills to pay")).findAllByText("₹12,500.125")).length).toBe(2);
    world.fail.clear();
    await userEvent.click(within(bank).getByRole("button", { name: "Try again" }));
    expect(await within(bank).findByText("Current account")).toBeVisible();
  });

  it("reads a month by keyboard or pointer, and offers the same figures as a table", async () => {
    renderHome(makeWorld(BOOKS));
    const cash = section("Cash in and out");
    const readout = await within(cash).findByTestId("cash-readout-INR");
    // The latest month is read first.
    expect(readout).toHaveTextContent("Nov 2026");
    expect(readout).toHaveTextContent("₹9,99,99,99,99,99,99,99,99,999.1234");
    expect(within(cash).getByRole("list", { name: "Legend" })).toHaveTextContent(
      "Money inMoney out",
    );
    within(cash)
      .getByRole("button", { name: /^Nov 2026/ })
      .focus();
    await userEvent.keyboard("{ArrowLeft}");
    expect(within(cash).getByRole("button", { name: /^Oct 2026/ })).toHaveFocus();
    expect(readout).toHaveTextContent("₹4.00");
    await userEvent.click(within(cash).getByRole("button", { name: "Show as table" }));
    const table = within(cash).getByRole("table");
    expect(within(table).getByText("₹9,99,99,99,99,99,99,99,99,996.6234")).toBeVisible();
  });

  it("keeps raw wire validation strict instead of guessing currency or locale separators", () => {
    for (const invalidWire of ["12,500.0000", "₹12,500.0000", "12.500,0000", "USD 12500.0000"]) {
      expect(displayMoney(invalidWire)).toBe("—");
    }
  });
});

describe("Home", () => {
  it("shows Today, the cards, cash and then Coming up, and repeats no Needs-you rows", async () => {
    renderHome(
      makeWorld({
        needs: [needItem()],
        done: [doneItem()],
        unreviewed: 1,
        coming: [comingItem()],
      }),
    );
    await screen.findByText(/Bill VB-9/);
    const headings = screen.getAllByRole("heading", { level: 2 }).map((h) => h.textContent);
    expect(headings).toEqual([
      "Today",
      "Bank accounts",
      "Money owed to you",
      "Bills to pay",
      "Profit this month",
      "Cash in and out",
      "Coming up",
    ]);
    expect(screen.getByRole("heading", { level: 1, name: "Home" })).toBeVisible();
    expect(screen.queryByText("Your books")).not.toBeInTheDocument();
    expect(screen.queryByText("Approve reopening a closed period")).not.toBeInTheDocument();
  });

  it("has no filled primary action: Copilot's entry is the shell's control", async () => {
    renderHome(makeWorld({ needs: [needItem()], coming: [comingItem()] }));
    await screen.findByText("1 to decide");
    await screen.findByText(/Bill VB-9/);
    const filled = Array.from(document.querySelectorAll("button, a")).filter((el) =>
      el.className.split(/\s+/).includes("bg-accent"),
    );
    expect(filled).toHaveLength(0);
  });

  it("shows a skeleton and then a specific error with a retry in each section on its own", async () => {
    const world = makeWorld({
      needs: [needItem()],
      coming: [comingItem()],
      fail: new Set(["coming"]),
    });
    renderHome(world);
    expect(screen.getByRole("status", { name: "Loading bank accounts" })).toBeVisible();
    expect(screen.getByRole("status", { name: "Loading what is coming up" })).toBeVisible();
    expect(await screen.findByText("1 to decide")).toBeVisible();
    expect(await within(section("Coming up")).findByRole("alert")).toHaveTextContent(
      /Couldn’t load what is coming up/,
    );
    world.fail.clear();
    await userEvent.click(within(section("Coming up")).getByRole("button", { name: "Try again" }));
    expect(await within(section("Coming up")).findByText(/Bill VB-9/)).toBeVisible();
  });
});

const ring = () => within(section("Today")).getByRole("img");
const checkRow = (name: RegExp) => within(section("Today")).getByRole("link", { name });

/** A workspace in use with nothing left to do. */
const CLEAR = {
  accounts: [{ ...BOOKS.accounts[0]!, to_review_count: 0 }],
  invoices: [total("INR", "PAID", 4, "77.0000")],
};

const yesterday = () => {
  const date = new Date();
  date.setDate(date.getDate() - 1);
  return dayKey(date);
};

describe("Today ring", () => {
  beforeEach(() => window.localStorage.clear());

  it("names each check's state and opens the page that clears it", async () => {
    renderHome(makeWorld({ ...BOOKS, needs: [needItem()] }));
    await waitFor(() => expect(ring()).toHaveAccessibleName("1 of 4 done"));
    expect(checkRow(/^Inbox/)).toHaveTextContent("1 to decide");
    expect(checkRow(/^Inbox/)).toHaveAttribute("href", "/app/tasks");
    expect(checkRow(/^Bank/)).toHaveTextContent("3 to review");
    expect(checkRow(/^Bank/)).toHaveAttribute("href", "/app/money/bank/review?account=bank-1");
    expect(checkRow(/^To collect/)).toHaveTextContent("2 overdue");
    expect(checkRow(/^To collect/)).toHaveAttribute("href", "/app/money/incoming?status=OVERDUE");
    expect(checkRow(/^To pay/)).toHaveTextContent("All clear");
    expect(screen.queryByText(/streak/)).toBeNull();
  });

  it("is not closed while a read is unanswered or failed", async () => {
    const world = makeWorld({ ...CLEAR, fail: new Set(["bills"]) });
    window.localStorage.setItem(
      streakKey("default"),
      JSON.stringify({ days: 2, lastClear: yesterday() }),
    );
    renderHome(world);
    // Before anything answers, nothing counts as done.
    expect(ring()).toHaveAccessibleName("0 of 4 done, 4 still checking");
    expect(checkRow(/^Inbox/)).toHaveTextContent("Checking");
    await waitFor(() => expect(ring()).toHaveAccessibleName("3 of 4 done, 1 couldn’t be checked"));
    expect(ring()).toHaveAttribute("data-closed", "false");
    expect(within(section("Today")).getByText("Couldn’t load")).toBeVisible();
    expect(screen.queryByText("All clear for today")).toBeNull();
    // Yesterday's streak still stands, and today is not added to it.
    expect(within(section("Today")).getByText("2-day streak")).toBeVisible();
    world.fail.clear();
    await userEvent.click(
      within(section("Today")).getByRole("button", { name: "Try again: To pay" }),
    );
    expect(await screen.findByText("All clear for today")).toBeVisible();
    expect(await within(section("Today")).findByText("3-day streak")).toBeVisible();
  });

  it("closes when all four are clear, in place of the rows, and keeps the streak", async () => {
    renderHome(makeWorld(CLEAR));
    expect(await screen.findByText("All clear for today")).toBeVisible();
    expect(ring()).toHaveAccessibleName("4 of 4 done");
    expect(ring()).toHaveAttribute("data-closed", "true");
    expect(within(section("Today")).queryByRole("list")).toBeNull();
    expect(await within(section("Today")).findByText("1-day streak")).toBeVisible();
    await waitFor(() =>
      expect(JSON.parse(window.localStorage.getItem(streakKey("default"))!)).toEqual({
        days: 1,
        lastClear: dayKey(new Date()),
      }),
    );
  });

  it("earns no streak in a workspace with nothing in it", async () => {
    renderHome(
      makeWorld({
        accounts: [{ ...BOOKS.accounts[0]!, book_balance: "0.0000", to_review_count: 0 }],
      }),
    );
    expect(await screen.findByText("All clear for today")).toBeVisible();
    await waitFor(() => expect(client.isFetching()).toBe(0));
    expect(screen.queryByText(/streak/)).toBeNull();
    expect(window.localStorage.getItem(streakKey("default"))).toBeNull();
  });

  it("still shows the ring when the device will not keep anything", async () => {
    vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => {
      throw new Error("blocked");
    });
    vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
      throw new Error("blocked");
    });
    renderHome(makeWorld(CLEAR));
    expect(await screen.findByText("All clear for today")).toBeVisible();
  });
});

describe("Coming up", () => {
  it("groups items by day, says Overdue in words, and keeps amounts exact with their currency", async () => {
    renderHome(
      makeWorld({
        coming: [
          comingItem({
            key: "receivable_due:r1",
            kind: "receivable_due",
            id: "r1",
            date: "2026-11-17",
            overdue: true,
            when_words: "Overdue by 3 days",
            title: "Invoice INV-7 to Orbit Traders is overdue",
            why: "Due on 17 Nov and still open.",
            amount: "99999999999999999999.1234",
            currency: "INR",
            open: { href_kind: "invoice", id: "inv-7" },
            record: { kind: "invoice", id: "inv-7" },
          }),
          comingItem(),
          comingItem({
            key: "period_end:fp1",
            kind: "period_end",
            id: "fp1",
            date: "2026-11-30",
            when_words: "In 10 days",
            title: "The 2026-11 period ends",
            why: "It is the open period.",
            amount: null,
            currency: null,
            open: { href_kind: "period_close", id: null },
            record: null,
          }),
        ],
      }),
    );
    const coming = section("Coming up");
    expect(await within(coming).findByText(/Invoice INV-7/)).toBeVisible();
    const headings = within(coming)
      .getAllByRole("heading", { level: 3 })
      .map((h) => h.textContent);
    expect(headings).toEqual(["Overdue", "Sun, Nov 22", "Mon, Nov 30"]);
    expect(within(coming).getByText("Overdue by 3 days")).toBeVisible();
    expect(within(coming).getByText("₹9,99,99,99,99,99,99,99,99,999.1234")).toBeVisible();
    expect(within(coming).getByText("₹450.00")).toBeVisible();
    // The next date ahead, and only it, carries the days left.
    expect(within(coming).getByRole("img")).toHaveAccessibleName("2 days left");
    // A title, date and amount say it; no sentence explains it again.
    expect(within(coming).queryByText("Due on 22 Nov and still open.")).toBeNull();
    const links = within(coming).getAllByRole("link", { name: "Open" });
    expect(links.map((a) => a.getAttribute("href"))).toEqual([
      "/app/money/invoices/inv-7",
      "/app/money/bills/bill-9",
      "/app/tools/close",
    ]);
  });

  it("offers Ask Copilot with the record, and hands over a document the books expect", async () => {
    const requests: CopilotRequest[] = [];
    renderHome(
      makeWorld({
        coming: [
          comingItem(),
          comingItem({
            key: "expected_bank_statement:acct-1",
            kind: "expected_bank_statement",
            id: "acct-1",
            date: "2026-11-21",
            when_words: "Expected tomorrow",
            title: "A bank statement for Current account 4411 is expected",
            why: "No statement was imported in the last 35 days.",
            amount: null,
            currency: null,
            open: { href_kind: "bank_account", id: "acct-1" },
            record: null,
            offer: "hand_copilot_document",
          }),
        ],
      }),
      { onRequest: (r) => requests.push(r) },
    );
    const coming = section("Coming up");
    await userEvent.click(await within(coming).findByRole("button", { name: "Ask Copilot" }));
    expect(
      within(coming).getByText("No statement was imported in the last 35 days."),
    ).toBeVisible();
    expect(requests[0]).toEqual({
      record: {
        kind: "bill",
        id: "bill-9",
        label: "Bill VB-9 from Acme Supplies falls due",
      },
    });
    await userEvent.click(
      within(coming).getByRole("button", { name: "Hand Copilot the document" }),
    );
    expect(requests[1]).toEqual({ addMenu: true });
    expect(within(coming).getAllByRole("button", { name: "Ask Copilot" })).toHaveLength(1);
  });
});
