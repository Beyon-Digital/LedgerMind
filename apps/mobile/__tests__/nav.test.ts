import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";

import {
  COMMON_NEW,
  DESTINATIONS,
  INNER_PAGES,
  MENU_SECTIONS,
  MORE_ROWS,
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
  it("has Home, Inbox, Add, Copilot and More in the bottom bar", () => {
    expect(DESTINATIONS.map((d) => d.label)).toEqual([
      "Home",
      "Inbox",
      "Add",
      "Copilot",
      "More",
    ]);
    expect(DESTINATIONS.map((d) => d.route)).toEqual([
      "/home",
      "/tasks",
      "/new",
      "/ask",
      "/menu",
    ]);
  });

  it("lists the web's pages in each section, in the web's order", () => {
    expect(
      MENU_SECTIONS.map((s) => [s.label, s.items.map((i) => i.route)]),
    ).toEqual([
      [
        "Sales",
        [
          "/money/incoming",
          "/sales/quotes",
          "/sales/orders",
          "/sales/payments",
          "/sales/credit-notes",
          "/projects",
        ],
      ],
      [
        "Purchases",
        [
          "/money/bills",
          "/expenses",
          "/procurement",
          "/purchases/payments",
          "/payments",
          "/purchases/vendor-credits",
          "/money/evidence",
        ],
      ],
      ["Banking", ["/banking", "/banking/review", "/banking/session"]],
      ["Items", ["/items", "/inventory", "/inventory/warehouses"]],
      ["Reports", ["/reports", "/treasury", "/group"]],
      ["Accounting", ["/accounting/accounts", "/journal", "/close", "/assets"]],
      ["Tax", ["/tax"]],
      ["Contacts", ["/contacts", "/sales/customers", "/purchases/vendors"]],
      // Settings is last, with the web's tabs. The workspace switch is the card on top.
      [
        "Settings",
        [
          "/settings",
          "/settings/team",
          "/ask/settings",
          "/ask/activity",
          "/automations",
          "/settings/email-in",
          "/audit",
        ],
      ],
    ]);
  });

  it("gives Add the web's groups, rows and operations", () => {
    expect(
      NEW_GROUPS.map((g) => [g.label, g.items.map((i) => i.label)]),
    ).toEqual([
      [
        "Customer",
        [
          "Invoice",
          "Quote",
          "Sales order",
          "Payment received",
          "Credit note",
          "Customer",
        ],
      ],
      ["Vendor", ["Bill", "Expense", "Purchase order", "Pay bills", "Vendor"]],
      ["Other", ["Journal entry", "Item", "Upload document"]],
    ]);
    // The same server operation as the web row, so the same roles are offered
    // it.
    const web = readFileSync(
      join(__dirname, "../../web/src/lib/adaptive/actions.ts"),
      "utf8",
    );
    for (const entry of NEW) expect(web).toContain(`"${entry.operation}"`);
  });

  it("opens every section from one row of More, and says what each page is for", () => {
    expect(MORE_ROWS.map((row) => row.id)).toEqual([
      "sales",
      "purchases",
      "banking",
      "tax",
      "contacts",
      "items",
      "reports",
      "accounting",
      "settings",
    ]);
    expect(MORE_ROWS.map((row) => row.id).sort()).toEqual(
      MENU_SECTIONS.map((section) => section.id).sort(),
    );
    for (const page of MENU) expect(page.about).toBeTruthy();
    for (const entry of NEW) expect(entry.about).toBeTruthy();
    expect(COMMON_NEW.every((id) => NEW.some((entry) => entry.id === id))).toBe(
      true,
    );
  });

  it("points every tab, page and Add action at a screen that exists", () => {
    const patterns = APP_ROUTES.map(
      (route) => new RegExp(`^${route.replace(/\[[^\]]+\]/g, "[^/]+")}$`),
    );
    const missing = [
      ...DESTINATIONS,
      ...MENU,
      ...NEW,
      ...Object.values(INNER_PAGES).flat(),
      ...MORE_ROWS.map((row) => ({ route: row.start ?? `/menu/${row.id}` })),
    ]
      .map((i) => i.route.split("?")[0]!)
      .filter((route) => !patterns.some((pattern) => pattern.test(route)));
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
    expect(activeDestination("/chats")).toBe("ask");
    expect(activeDestination("/ask/settings")).toBe("ask");
    expect(activeDestination("/ask/activity")).toBe("ask");
    expect(activeDestination("/money/incoming")).toBe("menu");
    expect(activeDestination("/banking")).toBe("menu");
    expect(activeDestination("/settings")).toBe("menu");
    expect(activeDestination("/menu/sales")).toBe("menu");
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
