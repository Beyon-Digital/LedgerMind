import { useCallback } from "react";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { resetClientEnvironment } from "@finops/api-client";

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
  figures: [
    { key: "ar_outstanding", currency: "INR", amount: "999999999999999.9999" },
    { key: "ar_overdue", currency: "INR", amount: "0.0001" },
    { key: "ar_outstanding", currency: "USD", amount: "10.5000" },
    { key: "ar_overdue", currency: "USD", amount: "0.0000" },
    { key: "ap_outstanding", currency: "INR", amount: "12500.1250" },
    { key: "ap_overdue", currency: "INR", amount: "0.0000" },
  ],
  income: [
    {
      month: "2026-11",
      currency: "INR",
      income: "100.0000",
      expense: "12600.1250",
      net_profit: "-12500.1250",
    },
  ],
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
    const owed = section("Invoices owed to you");
    expect(await within(owed).findByText("₹99,99,99,99,99,99,999.9999")).toBeVisible();
    expect(within(owed).getByText("$10.50")).toBeVisible();
    expect(within(owed).getByText("₹0.0001")).toBeVisible();
    expect(within(owed).getByRole("link", { name: "New invoice" })).toHaveAttribute(
      "href",
      "/app/money/invoices/new",
    );
    const bills = section("Bills to pay");
    expect(within(bills).getByText("₹12,500.125")).toBeVisible();
    expect(within(bills).getByRole("link", { name: "New bill" })).toBeVisible();
    const profit = section("Profit and loss this month");
    expect(await within(profit).findByText("Net loss")).toBeVisible();
    expect(within(profit).getByText("-₹12,500.125")).toBeVisible();
  });

  it("keeps a failed card to itself, with a retry", async () => {
    const world = makeWorld({ ...BOOKS, fail: new Set(["banks"]) });
    renderHome(world);
    const bank = section("Bank accounts");
    expect(await within(bank).findByRole("alert")).toHaveTextContent("Couldn’t load bank accounts");
    expect(await within(section("Bills to pay")).findByText("₹12,500.125")).toBeVisible();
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
  it("shows Needs you, the cards, cash and then Coming up, with Done for you left to the Inbox", async () => {
    renderHome(
      makeWorld({
        needs: [needItem()],
        done: [doneItem()],
        unreviewed: 1,
        coming: [comingItem()],
      }),
    );
    await screen.findByText("Approve reopening a closed period");
    const headings = screen.getAllByRole("heading", { level: 2 }).map((h) => h.textContent);
    expect(headings).toEqual([
      "Needs you",
      "Bank accounts",
      "Invoices owed to you",
      "Bills to pay",
      "Profit and loss this month",
      "Cash in and out",
      "Coming up",
    ]);
    expect(screen.getByRole("heading", { level: 1, name: "Home" })).toBeVisible();
    expect(screen.queryByText("Your books")).not.toBeInTheDocument();
  });

  it("has no filled primary action: Copilot's entry is the shell's control", async () => {
    renderHome(makeWorld({ needs: [needItem()], coming: [comingItem()] }));
    await screen.findByText("Approve reopening a closed period");
    await screen.findByText(/Bill VB-9/);
    const filled = Array.from(document.querySelectorAll("button, a")).filter((el) =>
      el.className.split(/\s+/).includes("bg-accent"),
    );
    expect(filled).toHaveLength(0);
  });

  it("shows the first five Needs-you rows, the count in text, and See all to Tasks", async () => {
    const needs = Array.from({ length: 7 }, (_, i) =>
      needItem({
        key: `approval:n${i}`,
        id: `n${i}`,
        title: `Request ${i}`,
        decide: { kind: "none", why: "Open the record to decide this" },
      }),
    );
    renderHome(makeWorld({ needs }));
    const needsYou = section("Needs you");
    expect(await within(needsYou).findByText("Request 0")).toBeVisible();
    expect(within(needsYou).getAllByRole("listitem")).toHaveLength(5);
    expect(within(needsYou).queryByText("Request 5")).not.toBeInTheDocument();
    expect(within(needsYou).getByText("7 waiting")).toBeVisible();
    expect(within(needsYou).getByRole("link", { name: "See all 7" })).toHaveAttribute(
      "href",
      "/app/tasks",
    );
  });

  it("keeps what a held change does behind a disclosure on Home, with the decision in view", async () => {
    renderHome(
      makeWorld({
        needs: [
          needItem({
            key: "approval:held-1",
            id: "held-1",
            title: "Review a change Copilot wants to make",
            readable: doneItem().readable,
            waiting_reason: {
              code: "policy_hold",
              words: "Held: every action waits for a person (Review everything)",
            },
            decide: {
              kind: "reject_only",
              why: "Approving here would not run it",
              reject: { via: "workflow.approval.decide", id: "held-1" },
              ask_copilot: { kind: "ai_action", id: "held-1" },
            },
          }),
        ],
      }),
    );
    const needsYou = section("Needs you");
    expect(await within(needsYou).findByText("What it changes")).toBeVisible();
    expect(within(needsYou).getByText("No ledger account is touched.")).not.toBeVisible();
    expect(within(needsYou).getByText("Approving here would not run it")).toBeVisible();
    expect(within(needsYou).getByRole("button", { name: "Reject" })).toBeEnabled();
    expect(within(needsYou).queryByRole("button", { name: "Approve" })).not.toBeInTheDocument();
  });

  it("leaves Needs you out when nothing does, and keeps the same layout", async () => {
    renderHome(makeWorld());
    expect(await screen.findByText("Nothing due in 14 days.")).toBeVisible();
    await waitFor(() =>
      expect(screen.queryByRole("heading", { name: "Needs you" })).not.toBeInTheDocument(),
    );
    for (const name of ["Bank accounts", "Cash in and out", "Coming up"]) {
      expect(screen.getByRole("heading", { name })).toBeVisible();
    }
  });

  it("shows a skeleton and then a specific error with a retry in each section on its own", async () => {
    const world = makeWorld({
      needs: [needItem()],
      coming: [comingItem()],
      fail: new Set(["coming"]),
    });
    renderHome(world);
    expect(screen.getByRole("status", { name: "Loading what needs you" })).toBeVisible();
    expect(screen.getByRole("status", { name: "Loading what is coming up" })).toBeVisible();
    expect(await screen.findByText("Approve reopening a closed period")).toBeVisible();
    expect(await within(section("Coming up")).findByRole("alert")).toHaveTextContent(
      /Couldn’t load what is coming up/,
    );
    world.fail.clear();
    await userEvent.click(within(section("Coming up")).getByRole("button", { name: "Try again" }));
    expect(await within(section("Coming up")).findByText(/Bill VB-9/)).toBeVisible();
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
