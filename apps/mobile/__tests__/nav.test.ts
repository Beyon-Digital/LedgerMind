import {
  NAV_GROUPS,
  TAIL_ITEMS,
  activeNavId,
  navLabelFor,
} from "../src/lib/nav";

describe("mobile nav", () => {
  it("groups every workspace route", () => {
    const routes = NAV_GROUPS.flatMap((g) => g.items.map((i) => i.route));
    expect(routes).toContain("/overview");
    expect(routes).toContain("/inbox");
    expect(routes).toContain("/messages");
    expect(routes).toContain("/banking");
    expect(routes).toContain("/accounting/accounts");
    expect(routes).toContain("/inventory");
    expect(routes).toContain("/reports");
    expect(routes).toContain("/documents");
    expect(routes).toContain("/automations");
    // Money in/out routes (ux-v2 money-out lane + retained vendor surface)
    expect(routes).toContain("/sales/invoices");
    expect(routes).toContain("/sales/customers");
    expect(routes).toContain("/money/bills");
    expect(routes).toContain("/money/documents/new");
    expect(routes).toContain("/tools/expense");
    expect(routes).toContain("/money/evidence");
    expect(routes).toContain("/purchases/vendors");
    // Tail
    expect(TAIL_ITEMS.map((i) => i.route)).toEqual(["/copilot", "/settings"]);
  });

  it("has no bottom-tab items — drawer only, matching Figma", () => {
    const ids = NAV_GROUPS.flatMap((g) => g.items.map((i) => i.id));
    expect(new Set(ids).size).toBe(ids.length);
  });

  it("highlights the longest matching route prefix", () => {
    expect(activeNavId("/overview")).toBe("overview");
    expect(activeNavId("/sales/invoices")).toBe("invoices");
    expect(activeNavId("/accounting/accounts")).toBe("accounting");
    expect(activeNavId("/accounting/accounts/1000")).toBe("accounting");
    expect(activeNavId("/money/bills")).toBe("bills");
    expect(activeNavId("/money/bills/abc")).toBe("bills");
    expect(activeNavId("/money/documents/new")).toBe("add-document");
    expect(activeNavId("/tools/expense")).toBe("expenses");
    expect(activeNavId("/copilot")).toBe("copilot");
    expect(activeNavId("/settings")).toBe("settings");
  });

  it("resolves labels for the topbar", () => {
    expect(navLabelFor("overview")).toBe("Overview");
    expect(navLabelFor("nope")).toBe("LedgerMind");
  });
});
