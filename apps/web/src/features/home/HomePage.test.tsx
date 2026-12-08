import { useCallback } from "react";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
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
    total("USD", "AWAITING_PAYMENT", 1, "12.0000"),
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

/** The one link a tile is. */
const tile = (name: string) => within(section(name)).getByRole("link");

describe("Home tiles", () => {
  it("shows each tile's amounts as the server's text, per currency, never added across", async () => {
    renderHome(makeWorld(BOOKS));
    const bank = section("In the bank");
    expect(
      await within(bank).findByText("₹9,99,99,99,99,99,99,99,99,99,99,999.9999"),
    ).toBeVisible();
    expect(tile("In the bank")).toHaveAttribute("href", "/app/money/bank/review?account=bank-1");
    expect(tile("In the bank")).toHaveTextContent("3 to review");
    const owed = section("Owed to you");
    // Overdue and not yet due in all, added exactly past fifteen digits.
    expect(await within(owed).findByText("₹1,00,00,00,00,00,00,000.00")).toBeVisible();
    expect(within(owed).getByText("₹0.0001 overdue")).toBeVisible();
    // Another currency stands on its own line.
    expect(within(owed).getByText("$12.00")).toBeVisible();
    // Drafts and paid documents are not owed.
    expect(owed).not.toHaveTextContent("$10.50");
    expect(owed).not.toHaveTextContent("$77.00");
    expect(tile("Owed to you")).toHaveAttribute("href", "/app/money/incoming");
    const bills = section("To pay");
    expect(await within(bills).findByText("₹12,500.125")).toBeVisible();
    expect(bills).toHaveTextContent("None overdue");
    expect(tile("To pay")).toHaveAttribute("href", "/app/money/bills");
    expect(screen.queryByRole("link", { name: /^View |^See all|^Reports$/ })).toBeNull();
  });

  it("adds a currency's accounts exactly, and gives no total when a balance is unknown", async () => {
    const account = BOOKS.accounts[0]!;
    renderHome(
      makeWorld({
        accounts: [
          { ...account, book_balance: "0.1000", to_review_count: 0 },
          { ...account, bank_account_id: "bank-2", book_balance: "0.2000", to_review_count: 0 },
          { ...account, bank_account_id: "bank-3", currency: "USD", book_balance: null },
          { ...account, bank_account_id: "bank-4", currency: "USD", book_balance: "5.0000" },
        ],
      }),
    );
    const bank = section("In the bank");
    expect(await within(bank).findByText("₹0.30")).toBeVisible();
    expect(within(bank).getByText("USD —")).toBeVisible();
    expect(bank).not.toHaveTextContent("$5.00");
    expect(bank).toHaveTextContent("4 accounts · 6 to review");
  });

  it("never writes a zero or nothing for a read that has not answered", async () => {
    renderHome(makeWorld(BOOKS));
    for (const name of ["In the bank", "Profit", "Owed to you", "To pay"]) {
      expect(within(section(name)).getByRole("status")).toBeVisible();
      expect(section(name)).not.toHaveTextContent(/₹|Nothing|No accounts|0/);
    }
    expect(await within(section("To pay")).findByText("₹12,500.125")).toBeVisible();
  });

  it("hangs a loss below the zero line, says loss, and draws only this month solid", async () => {
    renderHome(makeWorld(BOOKS));
    expect(await screen.findByRole("region", { name: "Loss" })).toBeVisible();
    const profit = section("Loss");
    expect(within(profit).getByText("-₹12,500.125")).toBeVisible();
    expect(tile("Loss")).toHaveAttribute("href", "/app/tools/reports");
    const chart = within(profit).getByRole("list", { name: "Net profit by month, INR" });
    const [october, november] = within(chart).getAllByRole("listitem");
    expect(october).toHaveTextContent("Oct 2026: net profit ₹250.00");
    expect(november).toHaveTextContent("Nov 2026: net loss -₹12,500.125");
    const month = (key: string) => profit.querySelector<HTMLElement>(`[data-month="${key}"]`)!;
    const zero = (key: string) => month(key).querySelector<HTMLElement>(".lm-spark-zero")!;
    const bar = (key: string) => month(key).querySelector<HTMLElement>("[data-sign]")!;
    // The loss starts at the zero line and goes down; the profit ends on it.
    expect(bar("2026-11")).toHaveAttribute("data-sign", "loss");
    expect(bar("2026-11").style.top).toBe(zero("2026-11").style.top);
    expect(bar("2026-10")).toHaveAttribute("data-sign", "profit");
    expect(bar("2026-10").style.top).toBe("");
    expect(parseFloat(bar("2026-10").style.bottom)).toBeCloseTo(
      100 - parseFloat(zero("2026-10").style.top),
    );
    // 250 against 12,500.125: the picture keeps that proportion.
    expect(parseFloat(bar("2026-10").style.height)).toBeLessThan(
      parseFloat(bar("2026-11").style.height) / 40,
    );
    expect(bar("2026-11")).toHaveClass("bg-on-area");
    expect(bar("2026-10")).toHaveClass("bg-on-area-faint");
  });

  it("keeps a failed tile to itself, with a retry", async () => {
    const world = makeWorld({ ...BOOKS, fail: new Set(["banks"]) });
    renderHome(world);
    const bank = section("In the bank");
    expect(await within(bank).findByRole("alert")).toHaveTextContent("Couldn’t load bank accounts");
    expect(within(bank).queryByRole("link")).toBeNull();
    expect(bank).not.toHaveTextContent(/₹|No accounts/);
    expect(await within(section("To pay")).findByText("₹12,500.125")).toBeVisible();
    world.fail.clear();
    await userEvent.click(within(bank).getByRole("button", { name: "Try again" }));
    expect(
      await within(bank).findByText("₹9,99,99,99,99,99,99,99,99,99,99,999.9999"),
    ).toBeVisible();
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
  it("shows the four figures, cash and then Coming up, and repeats no Needs-you rows", async () => {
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
      "In the bank",
      "Profit",
      "Owed to you",
      "To pay",
      "Cash in and out",
      "Coming up",
    ]);
    expect(screen.getByRole("heading", { level: 1, name: "Home" })).toBeVisible();
    expect(screen.queryByText("Your books")).not.toBeInTheDocument();
    expect(screen.queryByText("Approve reopening a closed period")).not.toBeInTheDocument();
  });

  it("has no filled primary action: Copilot's entry is the shell's control", async () => {
    renderHome(makeWorld({ needs: [needItem()], coming: [comingItem()] }));
    await screen.findByRole("button", { name: /^Today: 3 of 4 done/ });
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
    expect(await screen.findByRole("button", { name: /^Today: 3 of 4 done/ })).toBeVisible();
    expect(await within(section("Coming up")).findByRole("alert")).toHaveTextContent(
      /Couldn’t load what is coming up/,
    );
    world.fail.clear();
    await userEvent.click(within(section("Coming up")).getByRole("button", { name: "Try again" }));
    expect(await within(section("Coming up")).findByText(/Bill VB-9/)).toBeVisible();
  });
});

const todayButton = () => screen.getByRole("button", { name: /^Today: / });
const dialog = () => screen.getByRole("dialog", { name: "Today" });
/** Opens Today without waiting, so reads still in flight can be seen. */
const openToday = () => fireEvent.click(todayButton());
const ring = () => within(dialog()).getByRole("img");
const checkRow = (name: RegExp) => within(dialog()).getByRole("link", { name });
const headline = () => within(dialog()).getByRole("status");
const filledDays = () =>
  within(within(dialog()).getByRole("list", { name: "Last seven days" }))
    .getAllByRole("listitem")
    .map((day) => day.getAttribute("data-clear") === "true");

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

describe("Today", () => {
  beforeEach(() => window.localStorage.clear());

  it("is a header button until asked for, then names each check and its page", async () => {
    renderHome(makeWorld({ ...BOOKS, needs: [needItem()] }));
    expect(screen.queryByRole("dialog")).toBeNull();
    await waitFor(() =>
      expect(todayButton()).toHaveAccessibleName("Today: 1 of 4 done, 0 day streak"),
    );
    openToday();
    expect(ring()).toHaveAccessibleName("1 of 4 done");
    expect(headline()).toHaveTextContent("1 of 4 done");
    expect(checkRow(/^Inbox/)).toHaveTextContent("1 to decide");
    expect(checkRow(/^Inbox/)).toHaveAttribute("href", "/app/tasks");
    expect(checkRow(/^Bank/)).toHaveTextContent("3 to review");
    expect(checkRow(/^Bank/)).toHaveAttribute("href", "/app/money/bank/review?account=bank-1");
    expect(checkRow(/^To collect/)).toHaveTextContent("2 overdue");
    expect(checkRow(/^To collect/)).toHaveAttribute("href", "/app/money/incoming?status=OVERDUE");
    expect(checkRow(/^To pay/)).toHaveTextContent("All clear");
    expect(within(dialog()).getByText("0 days")).toBeVisible();
    expect(filledDays()).toEqual([false, false, false, false, false, false, false]);
  });

  it("closes and goes to the page when a check is chosen, and returns focus on Escape", async () => {
    renderHome(makeWorld(BOOKS));
    await userEvent.click(todayButton());
    await userEvent.keyboard("{Escape}");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(todayButton()).toHaveFocus();
    await userEvent.click(todayButton());
    await userEvent.click(
      await within(dialog()).findByRole("link", { name: /^To collect.*overdue/ }),
    );
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(`${window.location.pathname}${window.location.search}`).toBe(
      "/app/money/incoming?status=OVERDUE",
    );
  });

  it("is not closed while a read is unanswered or failed", async () => {
    const world = makeWorld({ ...CLEAR, fail: new Set(["bills"]) });
    window.localStorage.setItem(
      streakKey("default"),
      JSON.stringify({ days: 2, lastClear: yesterday() }),
    );
    renderHome(world);
    openToday();
    // Before anything answers, nothing counts as done.
    expect(ring()).toHaveAccessibleName("0 of 4 done, 4 still checking");
    expect(checkRow(/^Inbox/)).toHaveTextContent("Checking");
    await waitFor(() => expect(ring()).toHaveAccessibleName("3 of 4 done, 1 couldn’t be checked"));
    expect(ring()).toHaveAttribute("data-closed", "false");
    expect(within(dialog()).getByText("Couldn’t load")).toBeVisible();
    expect(headline()).not.toHaveTextContent("All clear");
    // Yesterday's streak still stands, and today is not added to it.
    expect(within(dialog()).getByText("2 days")).toBeVisible();
    expect(filledDays()).toEqual([false, false, false, false, true, true, false]);
    world.fail.clear();
    await userEvent.click(within(dialog()).getByRole("button", { name: "Try again: To pay" }));
    await waitFor(() => expect(headline()).toHaveTextContent("All clear"));
    expect(await within(dialog()).findByText("3 days")).toBeVisible();
    expect(filledDays()).toEqual([false, false, false, false, true, true, true]);
  });

  it("keeps the streak while Home is open, without Today being opened", async () => {
    renderHome(makeWorld(CLEAR));
    await waitFor(() =>
      expect(todayButton()).toHaveAccessibleName("Today: 4 of 4 done, 1 day streak"),
    );
    expect(todayButton()).toHaveTextContent("1");
    await waitFor(() =>
      expect(JSON.parse(window.localStorage.getItem(streakKey("default"))!)).toEqual({
        days: 1,
        lastClear: dayKey(new Date()),
      }),
    );
    openToday();
    expect(headline()).toHaveTextContent("All clear");
    expect(ring()).toHaveAccessibleName("4 of 4 done");
    expect(ring()).toHaveAttribute("data-closed", "true");
    expect(within(dialog()).getByText("1 day")).toBeVisible();
  });

  it("earns no streak in a workspace with nothing in it", async () => {
    renderHome(
      makeWorld({
        accounts: [{ ...BOOKS.accounts[0]!, book_balance: "0.0000", to_review_count: 0 }],
      }),
    );
    await waitFor(() =>
      expect(todayButton()).toHaveAccessibleName("Today: 4 of 4 done, 0 day streak"),
    );
    await waitFor(() => expect(client.isFetching()).toBe(0));
    expect(window.localStorage.getItem(streakKey("default"))).toBeNull();
  });

  it("still shows Today when the device will not keep anything", async () => {
    vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => {
      throw new Error("blocked");
    });
    vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => {
      throw new Error("blocked");
    });
    renderHome(makeWorld(CLEAR));
    openToday();
    await waitFor(() => expect(headline()).toHaveTextContent("All clear"));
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
