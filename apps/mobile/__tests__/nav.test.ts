import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";

import {
  DESTINATIONS,
  MENU_SECTIONS,
  NEW_GROUPS,
  activeDestination,
  navEntryFor,
  navLabelFor,
} from "../src/lib/nav";

const MENU = MENU_SECTIONS.flatMap((s) => s.items);
const NEW = NEW_GROUPS.flatMap((g) => g.items);

/** Every address the app's route files serve, groups left out. */
const APP_ROUTES = (
  readdirSync(join(__dirname, "../src/app"), { recursive: true }) as string[]
)
  .filter((file) => file.endsWith(".tsx") && !file.endsWith("_layout.tsx"))
  .map(
    (file) =>
      `/${file}`
        .replace(/\\/g, "/")
        .replace(/\/\([^)]+\)/g, "")
        .replace(/\.tsx$/, "")
        .replace(/\/index$/, "") || "/",
  );

describe("mobile nav (standard layout)", () => {
  it("has Home, Inbox, +, Copilot and Menu in the bottom bar", () => {
    expect(DESTINATIONS.map((d) => d.label)).toEqual([
      "Home",
      "Inbox",
      "New",
      "Copilot",
      "Menu",
    ]);
    expect(DESTINATIONS.map((d) => d.route)).toEqual([
      "/home",
      "/tasks",
      "/new",
      "/ask",
      "/menu",
    ]);
  });

  it("every screen stays reachable through the Menu", () => {
    const routes = MENU.map((t) => t.route);
    for (const route of [
      "/home",
      "/money/incoming",
      "/projects",
      "/money/bills",
      "/tools/expense",
      "/procurement",
      "/payments",
      "/money/evidence",
      "/banking",
      "/banking/review",
      "/banking/session",
      "/inventory",
      "/reports",
      "/treasury",
      "/group",
      "/accounting/accounts",
      "/journal",
      "/close",
      "/assets",
      "/tax",
      "/sales/customers",
      "/purchases/vendors",
    ]) {
      expect(routes).toContain(route);
    }
    // Settings is last, and holds AI, automations, the audit log and the
    // workspace switch (requirement 9.5 for the AI pages).
    const settings = MENU_SECTIONS.at(-1)!;
    expect(settings.id).toBe("settings");
    expect(settings.items.map((i) => i.route)).toEqual([
      "/settings",
      "/ask/settings",
      "/ask/activity",
      "/automations",
      "/audit",
      "/workspace",
    ]);
  });

  it("groups + New by Customer, Vendor and Other, in the standard words", () => {
    expect(
      NEW_GROUPS.map((g) => [g.label, g.items.map((i) => i.label)]),
    ).toEqual([
      ["Customer", ["Invoice", "Receive payment", "Customer"]],
      ["Vendor", ["Bill", "Expense", "Purchase order", "Pay bills", "Vendor"]],
      ["Other", ["Journal entry", "Upload document"]],
    ]);
  });

  it("points every tab, menu page and + New action at a screen that exists", () => {
    const missing = [...DESTINATIONS, ...MENU, ...NEW]
      .map((i) => i.route.split("?")[0]!)
      .filter((route) => !APP_ROUTES.includes(route));
    expect(missing).toEqual([]);
  });

  it("nav ids are unique", () => {
    const ids = [...DESTINATIONS, ...MENU, ...NEW].map((i) => i.id);
    expect(new Set(ids).size).toBe(ids.length);
  });

  it("maps sub-surfaces back to their destination tab", () => {
    expect(activeDestination("/home")).toBe("home");
    expect(activeDestination("/tasks")).toBe("tasks");
    expect(activeDestination("/ask")).toBe("ask");
    expect(activeDestination("/messages")).toBe("ask");
    expect(activeDestination("/ask/settings")).toBe("ask");
    expect(activeDestination("/ask/activity")).toBe("ask");
    expect(activeDestination("/money/incoming")).toBe("menu");
    expect(activeDestination("/banking")).toBe("menu");
    expect(activeDestination("/settings")).toBe("menu");
    expect(activeDestination("/nope")).toBe("");
  });

  it("resolves labels for the context bar", () => {
    expect(navLabelFor("/home")).toBe("Home");
    expect(navLabelFor("/money/incoming")).toBe("Invoices");
    expect(navLabelFor("/ask")).toBe("Copilot");
    expect(navLabelFor("/ask/settings")).toBe("AI settings");
    expect(navLabelFor("/ask/activity")).toBe("AI activity");
    expect(navLabelFor("/nope")).toBe("LedgerMind");
  });

  it("gives a screen the icon of its tab or tile", () => {
    expect(navEntryFor("/menu")?.icon).toBe("menu");
    expect(navEntryFor("/money/incoming")?.icon).toBe("money-in");
    expect(navEntryFor("/money/bills")?.icon).toBe("money-out");
    expect(navEntryFor("/accounting/accounts")?.icon).toBe("accounting");
    expect(navEntryFor("/ask/settings")?.icon).toBe("shield");
    expect(navEntryFor("/banking/review")?.label).toBe("To review");
    expect(navEntryFor("/nope")).toBeUndefined();
  });

  it("every screen shell names a route the catalog knows", () => {
    const root = join(__dirname, "../src/screens");
    const unknown: string[] = [];
    let shells = 0;
    for (const file of readdirSync(root, { recursive: true }) as string[]) {
      if (!file.endsWith(".tsx")) continue;
      const source = readFileSync(join(root, file), "utf8");
      shells += source.match(/<ScreenShell\b/g)?.length ?? 0;
      for (const [, route] of source.matchAll(
        /<ScreenShell\s+route="([^"]+)"/g,
      )) {
        if (!navEntryFor(route!)) unknown.push(`${file}: ${route}`);
      }
    }
    expect(shells).toBeGreaterThan(50);
    expect(unknown).toEqual([]);
  });
});
