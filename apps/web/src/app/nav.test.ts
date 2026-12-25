import { describe, expect, it } from "vitest";

import {
  LEGACY_REDIRECTS,
  placeOf,
  searchablePages,
  SECTIONS,
  sectionsFor,
  settingsHref,
} from "./nav";

/** Where an address ends up once a removed one has redirected. */
const landing = (href: string) => LEGACY_REDIRECTS[href] ?? href;

describe("the standard menu", () => {
  it("offers the sections in the order accounting apps use", () => {
    expect(SECTIONS.map((section) => section.label)).toEqual([
      "Home",
      "Sales",
      "Purchases",
      "Banking",
      "Items",
      "Reports",
      "Accounting",
      "Tax",
      "Contacts",
    ]);
  });

  it("lists each section's pages", () => {
    const pages = Object.fromEntries(
      SECTIONS.map((section) => [section.id, section.pages.map((page) => page.label)]),
    );
    expect(pages.sales).toEqual([
      "Invoices",
      "Recurring invoices",
      "Quotes",
      "Sales orders",
      "Payments received",
      "Credit notes",
      "Reminders",
      "Projects",
    ]);
    expect(pages.purchases).toEqual([
      "Bills",
      "Expenses",
      "Purchase orders",
      "Payments made",
      "Pay bills",
      "Payment runs",
      "Vendor credits",
      "Documents",
    ]);
    expect(pages.banking).toEqual(["Accounts", "To review", "Rules", "Reconcile"]);
    expect(pages.accounting).toEqual([
      "Chart of accounts",
      "Journal entries",
      "Close books",
      "Fixed assets",
      "Setup",
    ]);
  });

  it("names the tax section GST in India and Tax elsewhere", () => {
    const tax = (country?: string) =>
      sectionsFor(country).find((section) => section.id === "tax")?.label;
    expect(tax("IN")).toBe("GST");
    expect(tax("GB")).toBe("Tax");
    expect(tax(undefined)).toBe("Tax");
  });

  it("still reaches every screen the old hubs reached", () => {
    const reachable = new Set(searchablePages().map((entry) => entry.href));
    for (const old of [
      "/app/money/incoming",
      "/app/money/bills",
      "/app/money/bank",
      "/app/money/evidence",
      "/app/tools/payments",
      "/app/tools/expenses",
      "/app/tools/accounting",
      "/app/tools/close",
      "/app/tools/reports",
      "/app/tools/sales",
      "/app/tools/purchases",
      "/app/tools/inventory",
      "/app/tools/projects",
      "/app/tools/assets",
      "/app/tools/tax",
      "/app/tools/treasury",
      "/app/tools/group",
      "/app/tools/automations",
      "/app/ask/activity",
      "/app/tools/audit",
      "/app/tools/items",
      "/app/tools/customers",
      "/app/tools/vendors",
    ]) {
      const target = landing(old === "/app/tools/payments" ? "/app/money/payments" : old);
      expect(reachable, old).toContain(target);
    }
  });

  it("belongs every record and form to a page", () => {
    const at = (path: string, search = "") => {
      const place = placeOf(path, search);
      return [place?.section.id, place?.page?.label ?? null];
    };
    expect(at("/app/money/invoices/h1/review")).toEqual(["sales", "Invoices"]);
    expect(at("/app/money/receipts/new")).toEqual(["sales", "Invoices"]);
    expect(at("/app/money/documents/new")).toEqual(["purchases", "Documents"]);
    expect(at("/app/tools/expense")).toEqual(["purchases", "Expenses"]);
    expect(at("/app/tools/payments")).toEqual(["purchases", "Pay bills"]);
    expect(at("/app/money/bank/match")).toEqual(["banking", "Reconcile"]);
    expect(at("/app/money/bank", "?session=s1")).toEqual(["banking", "Reconcile"]);
    expect(at("/app/money/bank")).toEqual(["banking", "Accounts"]);
    expect(at("/app/tools/inventory/warehouses")).toEqual(["items", "Warehouses"]);
    expect(at("/app/tools/inventory/items/i1")).toEqual(["items", "Stock"]);
    expect(at("/app/tools/vendors/p1")).toEqual(["contacts", "Vendors"]);
    expect(at("/app/ask/history")).toEqual(["copilot", null]);
    expect(placeOf("/app/nowhere")).toBeNull();
  });

  it("finds pages by their own names and by their section", () => {
    const find = (needle: string) =>
      searchablePages()
        .filter((entry) => `${entry.label} ${entry.keywords}`.toLowerCase().includes(needle))
        .map((entry) => entry.label);
    expect(find("journal")).toContain("Journal entries");
    expect(find("cash flow")).toContain("Cash flow forecast");
    expect(find("purchases")).toContain("Documents");
    expect(find("audit")).toContain("Audit log");
    expect(find("inbox")).toContain("Inbox");
  });
});

describe("removed addresses", () => {
  it("send the old hubs to Home", () => {
    expect(LEGACY_REDIRECTS["/app/money"]).toBe("/app/home");
    expect(LEGACY_REDIRECTS["/app/tools"]).toBe("/app/home");
  });

  it("send the AI and audit screens to their Settings tabs", () => {
    expect(LEGACY_REDIRECTS["/app/ask/settings"]).toBe("/app/settings?tab=ai");
    expect(LEGACY_REDIRECTS["/app/ask/activity"]).toBe(settingsHref("ai", "activity"));
    expect(LEGACY_REDIRECTS["/app/tools/automations"]).toBe(settingsHref("ai", "automations"));
    expect(LEGACY_REDIRECTS["/app/tools/audit"]).toBe(settingsHref("audit"));
  });
});
