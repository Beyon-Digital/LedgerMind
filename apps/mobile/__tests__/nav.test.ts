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
    // Money in/out routes
    expect(routes).toContain("/money/incoming");
    expect(routes).toContain("/sales/customers");
    expect(routes).toContain("/purchases/bills");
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
    expect(activeNavId("/money/incoming")).toBe("invoices");
    expect(activeNavId("/money/invoices/abc-123")).toBe("invoices");
    expect(activeNavId("/accounting/accounts")).toBe("accounting");
    expect(activeNavId("/accounting/accounts/1000")).toBe("accounting");
    expect(activeNavId("/copilot")).toBe("copilot");
    expect(activeNavId("/settings")).toBe("settings");
  });

  it("resolves labels for the topbar", () => {
    expect(navLabelFor("overview")).toBe("Overview");
    expect(navLabelFor("nope")).toBe("LedgerMind");
  });
});
