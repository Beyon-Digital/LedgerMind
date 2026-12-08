import { cleanup, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, describe, expect, it } from "vitest";

import { RoutePage } from "./routes";

afterEach(() => {
  cleanup();
  window.history.replaceState(null, "", "/");
});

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
    ["/app/tools/contacts", "Contacts"],
  ])("has a screen at %s", (address, title) => {
    open(address);
    expect(screen.getByRole("heading", { level: 1, name: title })).toBeVisible();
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
