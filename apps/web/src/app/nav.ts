//! The standard accounting menu (ADR-0014, `.kiro/specs/standard-layout`): one
//! table of sections and their pages, and where every address belongs in it. The
//! sidebar's highlight, the header's title and icon, Back and page search all
//! read from here.

import type { IconName } from "@finops/icons";

export interface PageEntry {
  label: string;
  href: string;
  /** The name in search, where the menu's is too short on its own. */
  search?: string;
}

export type SectionId =
  | "clients"
  | "home"
  | "sales"
  | "purchases"
  | "banking"
  | "items"
  | "reports"
  | "accounting"
  | "tax"
  | "contacts"
  | "copilot"
  | "inbox"
  | "settings";

export interface Section {
  id: SectionId;
  label: string;
  icon: IconName;
  href: string;
  /** Listed under the section while it is current. Empty for a single screen. */
  pages: PageEntry[];
}

/** A firm's clients (ADR-0018): above Home, in the menu of firm members only. */
export const CLIENTS: Section = {
  id: "clients",
  label: "Clients",
  icon: "group",
  href: "/app/firm",
  pages: [],
};
export const HOME: Section = {
  id: "home",
  label: "Home",
  icon: "home",
  href: "/app/home",
  pages: [],
};
export const COPILOT: Section = {
  id: "copilot",
  label: "Copilot",
  icon: "ask",
  href: "/app/ask",
  pages: [],
};
export const INBOX: Section = {
  id: "inbox",
  label: "Inbox",
  icon: "inbox",
  href: "/app/tasks",
  pages: [],
};
export const SETTINGS: Section = {
  id: "settings",
  label: "Settings",
  icon: "settings",
  href: "/app/settings",
  pages: [],
};

/** The reconciliation screen is Banking's own page with its session in view. */
export const RECONCILE_HREF = "/app/money/bank?view=reconcile";

function section(id: SectionId, label: string, icon: IconName, pages: PageEntry[]): Section {
  return { id, label, icon, href: pages[0]!.href, pages };
}

export const SECTIONS: Section[] = [
  HOME,
  section("sales", "Sales", "money-in", [
    { label: "Invoices", href: "/app/money/incoming" },
    { label: "Recurring invoices", href: "/app/sales/recurring" },
    { label: "Quotes", href: "/app/sales/quotes" },
    { label: "Sales orders", href: "/app/tools/sales" },
    { label: "Payments received", href: "/app/sales/payments" },
    { label: "Credit notes", href: "/app/sales/credit-notes" },
    { label: "Reminders", href: "/app/sales/reminders", search: "Payment reminders" },
    { label: "Projects", href: "/app/tools/projects" },
  ]),
  section("purchases", "Purchases", "money-out", [
    { label: "Bills", href: "/app/money/bills" },
    { label: "Expenses", href: "/app/tools/expenses" },
    { label: "Purchase orders", href: "/app/tools/purchases" },
    { label: "Payments made", href: "/app/purchases/payments" },
    { label: "Pay bills", href: "/app/money/payments" },
    { label: "Payment runs", href: "/app/money/payments/runs", search: "Payment runs" },
    { label: "Vendor credits", href: "/app/purchases/vendor-credits" },
    { label: "Documents", href: "/app/money/evidence" },
  ]),
  section("banking", "Banking", "bank", [
    { label: "Accounts", href: "/app/money/bank", search: "Bank accounts" },
    { label: "To review", href: "/app/money/bank/review", search: "Bank lines to review" },
    { label: "Rules", href: "/app/money/bank/rules", search: "Bank rules" },
    { label: "Reconcile", href: RECONCILE_HREF },
  ]),
  section("items", "Items", "package", [
    { label: "Items", href: "/app/tools/items" },
    { label: "Stock", href: "/app/tools/inventory" },
    { label: "Warehouses", href: "/app/tools/inventory/warehouses" },
  ]),
  section("reports", "Reports", "reports", [
    { label: "Reports", href: "/app/tools/reports" },
    { label: "Budgets", href: "/app/tools/reports/budgets" },
    { label: "Cash flow forecast", href: "/app/tools/treasury" },
    { label: "Group reporting", href: "/app/tools/group" },
  ]),
  section("accounting", "Accounting", "accounting", [
    { label: "Chart of accounts", href: "/app/tools/accounting" },
    { label: "Journal entries", href: "/app/tools/journal" },
    { label: "Close books", href: "/app/tools/close" },
    { label: "Fixed assets", href: "/app/tools/assets" },
    { label: "Setup", href: "/app/setup" },
  ]),
  // Returns and tax setup share one screen, which has its own tabs.
  { id: "tax", label: "Tax", icon: "tax", href: "/app/tools/tax", pages: [] },
  section("contacts", "Contacts", "customers", [
    { label: "All", href: "/app/tools/contacts", search: "All contacts" },
    { label: "Customers", href: "/app/tools/customers" },
    { label: "Vendors", href: "/app/tools/vendors" },
  ]),
];

/** The sections for a workspace: the tax section is "GST" in India, and a firm
 * member has Clients above Home. */
export function sectionsFor(country: string | null | undefined, firmMember = false): Section[] {
  const sections =
    country !== "IN"
      ? SECTIONS
      : SECTIONS.map((entry) => (entry.id === "tax" ? { ...entry, label: "GST" } : entry));
  return firmMember ? [CLIENTS, ...sections] : sections;
}

export type SettingsTab =
  | "business"
  | "team"
  | "tax"
  | "ai"
  | "email"
  | "data"
  | "appearance"
  | "audit";
export type AiView = "settings" | "activity" | "requests" | "automations";

export const SETTINGS_TABS: Array<{ id: SettingsTab; label: string }> = [
  { id: "business", label: "Business" },
  { id: "team", label: "Team" },
  { id: "tax", label: "Tax" },
  { id: "ai", label: "AI" },
  { id: "email", label: "Email-in" },
  { id: "data", label: "Data and API" },
  { id: "appearance", label: "Appearance" },
  { id: "audit", label: "Audit log" },
];

export function settingsHref(tab: SettingsTab, view?: AiView): string {
  if (tab === "business") return SETTINGS.href;
  const query = view && view !== "settings" ? `&view=${view}` : "";
  return `${SETTINGS.href}?tab=${tab}${query}`;
}

/** Removed and renamed addresses. Old links keep working by landing on the
 * screen that took over. */
export const LEGACY_REDIRECTS: Record<string, string> = {
  "/app/overview": "/app/home",
  "/app/inbox": "/app/tasks",
  "/app/money": "/app/home",
  "/app/tools": "/app/home",
  "/app/copilot": "/app/ask",
  "/app/messages": "/app/ask/history",
  "/app/banking": "/app/money/bank",
  "/app/sales/invoices": "/app/money/incoming",
  "/app/money/outgoing": "/app/money/bills",
  "/app/accounting": "/app/tools/accounting",
  "/app/accounting/accounts": "/app/tools/accounting",
  "/app/inventory": "/app/tools/inventory",
  "/app/reports": "/app/tools/reports",
  "/app/documents": "/app/money/evidence",
  "/app/tools/documents": "/app/money/evidence",
  "/app/purchases/bills": "/app/money/bills",
  "/app/sales/customers": "/app/tools/customers",
  "/app/purchases/vendors": "/app/tools/vendors",
  "/app/tools/procurement": "/app/tools/purchases",
  "/app/ask/settings": settingsHref("ai"),
  "/app/ask/activity": settingsHref("ai", "activity"),
  "/app/automations": settingsHref("ai", "automations"),
  "/app/tools/automations": settingsHref("ai", "automations"),
  "/app/tools/audit": settingsHref("audit"),
};

/** Screens whose address does not start with their page's. */
const BELONGS: Array<[RegExp, string]> = [
  [/^\/app\/money\/(invoices|receipts)(\/|$)/, "/app/money/incoming"],
  [/^\/app\/money\/documents(\/|$)/, "/app/money/evidence"],
  [/^\/app\/tools\/payments(\/|$)/, "/app/money/payments"],
  [/^\/app\/tools\/expense(\/|$)/, "/app/tools/expenses"],
  [/^\/app\/purchases\/expenses(\/|$)/, "/app/tools/expenses"],
  [/^\/app\/money\/bank\/(match|matched)$/, RECONCILE_HREF],
  [/^\/app\/workspace$/, SETTINGS.href],
];

export interface Place {
  section: Section;
  /** The menu page the screen is, or sits under; none for a single screen. */
  page: PageEntry | null;
  /** The screen is the menu entry itself, not something under it. */
  exact: boolean;
}

const under = (path: string, href: string): boolean => path === href || path.startsWith(`${href}/`);

/** Where an address belongs in the menu. */
export function placeOf(path: string, search = "", sections = SECTIONS): Place | null {
  // The firm screens belong to Clients whether or not the menu lists it.
  const all = [CLIENTS, ...sections.filter((item) => item !== CLIENTS), COPILOT, INBOX, SETTINGS];
  const entry = (href: string, exact: boolean): Place | null => {
    for (const item of all) {
      const page = item.pages.find((candidate) => candidate.href === href);
      if (page) return { section: item, page, exact };
      if (item.pages.length === 0 && item.href === href) {
        return { section: item, page: null, exact };
      }
    }
    return null;
  };
  if (path === "/app/money/bank") {
    const query = new URLSearchParams(search);
    if (query.has("session")) return entry(RECONCILE_HREF, false);
    if (query.get("view") === "reconcile") return entry(RECONCILE_HREF, true);
  }
  const alias = BELONGS.find(([pattern]) => pattern.test(path));
  if (alias) return entry(alias[1], false);
  // The longest address wins, so Warehouses is not taken for Stock.
  const href = all
    .flatMap((item) => (item.pages.length ? item.pages.map((page) => page.href) : [item.href]))
    .filter((candidate) => under(path, candidate))
    .sort((a, b) => b.length - a.length)[0];
  return href ? entry(href, href === path) : null;
}

/** Every address the menu links straight to, without its query. */
export const MENU_PATHS: ReadonlySet<string> = new Set(
  [CLIENTS, ...SECTIONS, COPILOT, INBOX, SETTINGS].flatMap((item) =>
    [item.href, ...item.pages.map((page) => page.href)].map((href) => href.split("?")[0]!),
  ),
);

export interface SearchEntry {
  label: string;
  href: string;
  icon: IconName;
  /** Other words that find it. */
  keywords: string;
}

/** Every screen page search can open. */
export function searchablePages(sections = SECTIONS): SearchEntry[] {
  const menu = [COPILOT, INBOX, ...sections].flatMap((item) =>
    item.pages.length
      ? item.pages.map((page) => ({
          label: page.search ?? page.label,
          href: page.href,
          icon: item.icon,
          keywords: item.label,
        }))
      : [{ label: item.label, href: item.href, icon: item.icon, keywords: "" }],
  );
  const settings: SearchEntry[] = [
    { label: SETTINGS.label, href: SETTINGS.href, icon: SETTINGS.icon, keywords: "Business" },
    ...(
      [
        ["Team", settingsHref("team"), "people roles invite permissions duty conflicts"],
        ["Tax setup", settingsHref("tax"), "GST registration"],
        ["AI settings", settingsHref("ai"), "Copilot model autonomy"],
        ["AI activity", settingsHref("ai", "activity"), "Copilot log"],
        ["AI requests", settingsHref("ai", "requests"), "Copilot prompts answers records export"],
        ["Automations", settingsHref("ai", "automations"), "rules reminders"],
        ["Sender details", "/app/settings/sender", "logo address bank UPI invoice"],
        ["Email-in", settingsHref("email"), "mailbox"],
        ["Data and API", settingsHref("data"), "export backup API keys webhooks"],
        ["Appearance", settingsHref("appearance"), "theme dark light"],
        ["Audit log", settingsHref("audit"), "trail approvals"],
        ["Import books", "/app/setup/import", "Tally Zoho Books QuickBooks migrate move opening"],
      ] as const
    ).map(([label, href, keywords]) => ({
      label,
      href,
      icon: SETTINGS.icon,
      keywords: `Settings ${keywords}`,
    })),
  ];
  return [...menu, ...settings];
}
