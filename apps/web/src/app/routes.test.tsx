import { cleanup, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, describe, expect, it } from "vitest";

import { RoutePage } from "./routes";

afterEach(() => {
  cleanup();
  window.history.replaceState(null, "", "/");
});

/** A page's code is fetched and compiled when it is first opened. That takes as
 * long as the machine takes, so the wait is for the page and not for a second;
 * a page that never comes still fails. */
const FETCH = { timeout: 20_000 };

function open(address: string) {
  window.history.replaceState(null, "", address);
  render(
    <QueryClientProvider client={new QueryClient()}>
      <RoutePage path={window.location.pathname} />
    </QueryClientProvider>,
  );
}

describe("routes", () => {
  it.each([
    ["/app/sales/quotes", "Quotes"],
    ["/app/sales/payments", "Payments received"],
    ["/app/sales/credit-notes", "Credit notes"],
    ["/app/purchases/payments", "Payments made"],
    ["/app/purchases/vendor-credits", "Vendor credits"],
    ["/app/purchases/expenses/new", "New expense"],
    ["/app/money/bank/review", "To review"],
    ["/app/money/bank/rules", "Bank rules"],
    ["/app/money/payments/advance", "Vendor advance"],
    ["/app/money/payments/runs", "Payment runs"],
    ["/app/money/payments/runs/new", "New payment run"],
    ["/app/money/payments/runs/run-1", "Payment run"],
    ["/app/money/bank/rules/new", "New rule"],
    ["/app/tools/contacts", "Contacts"],
    ["/app/tools/reports/budgets", "Budgets"],
    ["/app/setup/import", "Import books"],
    ["/app/tools/reports/budgets/new", "New budget"],
  ])(
    "has a screen at %s",
    async (address, title) => {
      open(address);
      expect(await screen.findByRole("heading", { level: 1, name: title }, FETCH)).toBeVisible();
    },
    30_000,
  );

  it("holds a page's place, without words, while its code is fetched", async () => {
    const placeholder = () => document.querySelector('[data-slot="page-loading"]');
    // A page no other test here opens: once fetched, a page shows at once.
    open("/app/tools/assets");
    expect(placeholder()).toHaveAttribute("aria-busy", "true");
    expect(placeholder()).toHaveTextContent("");
    expect(placeholder()?.querySelector('[data-slot="skeleton"]')).not.toBeNull();
    expect(await screen.findByRole("heading", { level: 1 }, FETCH)).toBeVisible();
    expect(placeholder()).toBeNull();

    cleanup();
    open("/app/tools/assets");
    expect(placeholder()).toBeNull();
    expect(screen.getByRole("heading", { level: 1 })).toBeVisible();
  }, 30_000);

  it.each(["/app/home", "/app/nowhere"])("shows %s at once, with nothing to fetch", (address) => {
    open(address);
    expect(document.querySelector('[data-slot="page-loading"]')).toBeNull();
    expect(document.body).not.toBeEmptyDOMElement();
    expect(document.body.textContent).not.toBe("");
  });

  it.each([
    ["/app", "/app/home"],
    ["/app/money", "/app/home"],
    ["/app/tools", "/app/home"],
    ["/app/money/outgoing", "/app/money/bills"],
    ["/app/ask/activity", "/app/settings?tab=ai&view=activity"],
    ["/app/tools/audit", "/app/settings?tab=audit"],
    ["/app/tools/audit?from=close", "/app/settings?tab=audit&from=close"],
  ])("redirects %s to %s without adding to Back", async (from, to) => {
    const before = window.history.length;
    open(from);
    await waitFor(() => expect(window.location.pathname + window.location.search).toBe(to));
    expect(window.history.length).toBe(before);
  });
});
