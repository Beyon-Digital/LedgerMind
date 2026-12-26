import { afterEach, describe, expect, it, vi } from "vitest";

import { goBack, historyDepth, navigate, replace } from "../lib/router";
import { parentScreen, showsBack } from "./back";

afterEach(() => {
  window.history.replaceState(null, "", "/");
  vi.restoreAllMocks();
});

describe("Back", () => {
  it("shows on every screen of a phone except those in the bottom bar", () => {
    for (const tab of ["/app/home", "/app/ask", "/app/tasks"]) {
      expect(showsBack(tab, "", true)).toBe(false);
    }
    for (const path of [
      "/app/tools/tax",
      "/app/ask/history",
      "/app/money/bills",
      "/app/settings",
    ]) {
      expect(showsBack(path, "", true)).toBe(true);
    }
    expect(showsBack("/app/ask", "?conversation=c1", true)).toBe(true);
  });

  it("is not needed on a wide screen for what the sidebar links to", () => {
    for (const page of ["/app/money/bills", "/app/tools/close", "/app/settings"]) {
      expect(showsBack(page, "", false)).toBe(false);
    }
    expect(showsBack("/app/tools/accounting", "", false)).toBe(false);
    expect(showsBack("/app/tools/accounting/accounts/1000", "", false)).toBe(true);
  });

  it.each([
    ["/app/ask/history", "/app/ask"],
    ["/app/money/invoices/h1", "/app/money/incoming"],
    ["/app/money/invoices/h1/review", "/app/money/invoices/h1"],
    ["/app/money/bills/b1/duplicate", "/app/money/bills/b1"],
    ["/app/money/documents/e1", "/app/money/evidence"],
    ["/app/money/payments/approve", "/app/money/payments"],
    ["/app/money/payments/advance", "/app/money/payments"],
    ["/app/money/bills", "/app/home"],
    ["/app/money/evidence", "/app/money/bills"],
    ["/app/money/bank/review", "/app/money/bank"],
    ["/app/money/bank/rules", "/app/money/bank"],
    ["/app/money/payments/runs", "/app/money/bills"],
    ["/app/money/payments/runs/run-1", "/app/money/payments/runs"],
    ["/app/money/bank/rules/edit", "/app/money/bank/rules"],
    ["/app/money/invoices/new", "/app/money/incoming"],
    ["/app/purchases/expenses/new", "/app/tools/expenses"],
    ["/app/tools/customers/p1", "/app/tools/customers"],
    ["/app/tools/inventory/items/i1", "/app/tools/inventory"],
    ["/app/tools/expense/c1/submitted", "/app/tools/expenses"],
    ["/app/tools/reports", "/app/home"],
    ["/app/tools/reports/budgets", "/app/tools/reports"],
    ["/app/setup/import", "/app/setup"],
    ["/app/setup/import/i1", "/app/setup/import"],
    ["/app/tools/tax/returns/r1/gstr1/2026-11", "/app/tools/tax"],
    ["/app/tools/reports/budgets/b1", "/app/tools/reports/budgets"],
    ["/app/settings", "/app/home"],
    ["/app/tools/journal", "/app/tools/accounting"],
    ["/app/tools/journal/j1", "/app/tools/journal"],
  ])("goes from %s to %s when there is nothing behind it", (path, parent) => {
    expect(parentScreen(path)).toBe(parent);
  });

  it("keeps a reconciliation session on the way back", () => {
    expect(showsBack("/app/money/bank", "?session=s1", false)).toBe(true);
    expect(parentScreen("/app/money/bank/match", "?session=s1&line=l1")).toBe(
      "/app/money/bank?session=s1",
    );
    expect(parentScreen("/app/money/bank", "?session=s1")).toBe("/app/money/bank");
    expect(parentScreen("/app/money/bank/matched", "?match=m1")).toBe("/app/money/bank");
  });

  it("sends a recovery screen back to where it was told, inside the app only", () => {
    const back = (to: string) => parentScreen("/app/recovery/unknown", `?back=${to}`);
    expect(back("%2Fapp%2Fmoney%2Fbills")).toBe("/app/money/bills");
    expect(back("https%3A%2F%2Fexample.com")).toBe("/app/home");
  });

  it("returns through the app's own screens, and to the parent from a shared link", () => {
    window.history.replaceState(null, "", "/app/tools/treasury");
    const back = vi.spyOn(window.history, "back").mockImplementation(() => undefined);
    goBack("/app/tools/reports");
    expect(back).not.toHaveBeenCalled();
    expect(window.location.pathname).toBe("/app/tools/reports");
    navigate("/app/settings");
    replace("/app/workspace");
    expect(historyDepth()).toBe(1);
    goBack("/app/home");
    expect(back).toHaveBeenCalledOnce();
  });
});
