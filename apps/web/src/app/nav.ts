import type { IconName } from "@finops/icons";

export interface NavEntry {
  id: string;
  label: string;
  href: string;
  icon: IconName;
}

/** v2.0.1 information architecture — four persistent destinations
 * (Home, Tasks, Money, Ask). Expert surfaces live behind "More tools";
 * they are role-appropriate destinations, not primary nav entries. */
export const DESTINATIONS: NavEntry[] = [
  { id: "home", label: "Home", href: "/app/home", icon: "home" },
  { id: "tasks", label: "Tasks", href: "/app/tasks", icon: "tasks" },
  { id: "money", label: "Money", href: "/app/money", icon: "money" },
  { id: "ask", label: "Ask", href: "/app/ask", icon: "ask" },
];

/** Secondary shell entries — "More tools" hub, workspace switcher,
 * settings. Rendered below the destinations in the wide sidebar and as
 * rail cells on medium widths; reachable from the compact top bar menu. */
export const SECONDARY_ENTRIES: NavEntry[] = [
  { id: "tools", label: "More tools", href: "/app/tools", icon: "menu" },
  { id: "workspace", label: "Workspace", href: "/app/workspace", icon: "refresh" },
  { id: "settings", label: "Settings", href: "/app/settings", icon: "settings" },
];

/** Expert tool hub entries — the "More tools" surface groups every
 * role-scoped workbench. Grouping follows the handoff's expert-tools
 * list; availability is capability-filtered at render time. */
export interface ToolEntry extends NavEntry {
  /** Short description for the tools grid card. */
  blurb: string;
  /** Roles this surface is representative for (informational). */
  roles: string[];
  group: "money" | "records" | "control" | "people";
}

export const TOOL_ENTRIES: ToolEntry[] = [
  {
    id: "incoming",
    label: "Money coming in",
    href: "/app/money/incoming",
    icon: "arrow",
    blurb: "Invoices, receipts and what customers owe",
    roles: ["owner"],
    group: "money",
  },
  {
    id: "outgoing",
    label: "Money going out",
    href: "/app/money/bills",
    icon: "money",
    blurb: "Bills, expenses and payments",
    roles: ["owner", "preparer", "approver", "releaser"],
    group: "money",
  },
  {
    id: "bank",
    label: "Bank activity",
    href: "/app/money/bank",
    icon: "bank",
    blurb: "Imported transactions and matching",
    roles: ["owner"],
    group: "money",
  },
  {
    id: "payments",
    label: "Payments",
    href: "/app/tools/payments",
    icon: "arrow",
    blurb: "Prepare, approve and release transfers",
    roles: ["preparer", "approver", "releaser"],
    group: "money",
  },
  {
    id: "expenses",
    label: "Expenses",
    href: "/app/tools/expense",
    icon: "receipt",
    blurb: "Employee expense submission and review",
    roles: ["employee", "approver"],
    group: "money",
  },
  {
    id: "accounting",
    label: "Accounting",
    href: "/app/tools/accounting",
    icon: "book",
    blurb: "Chart of accounts, journal and periods",
    roles: ["accountant", "controller"],
    group: "records",
  },
  {
    id: "close",
    label: "Close the month",
    href: "/app/tools/close",
    icon: "check",
    blurb: "Period checklist, blockers and close preview",
    roles: ["controller"],
    group: "records",
  },
  {
    id: "reports",
    label: "Reports",
    href: "/app/tools/reports",
    icon: "chart",
    blurb: "Business reports with source and freshness",
    roles: ["owner", "accountant", "auditor"],
    group: "records",
  },
  {
    id: "procurement",
    label: "Procurement",
    href: "/app/tools/procurement",
    icon: "package",
    blurb: "Purchase requests and order flow",
    roles: ["preparer"],
    group: "records",
  },
  {
    id: "inventory",
    label: "Inventory",
    href: "/app/tools/inventory",
    icon: "package",
    blurb: "Stock, item costs and adjustments",
    roles: ["operator"],
    group: "records",
  },
  {
    id: "projects",
    label: "Projects",
    href: "/app/tools/projects",
    icon: "trend",
    blurb: "Project profitability and time",
    roles: ["owner"],
    group: "records",
  },
  {
    id: "assets",
    label: "Assets",
    href: "/app/tools/assets",
    icon: "shield",
    blurb: "Fixed assets and depreciation schedules",
    roles: ["accountant"],
    group: "records",
  },
  {
    id: "tax",
    label: "Tax",
    href: "/app/tools/tax",
    icon: "document",
    blurb: "Tax readiness and filings",
    roles: ["accountant", "controller"],
    group: "control",
  },
  {
    id: "treasury",
    label: "Cash ahead",
    href: "/app/tools/treasury",
    icon: "trend",
    blurb: "Forecast, runway and treasury positions",
    roles: ["owner", "controller"],
    group: "control",
  },
  {
    id: "group",
    label: "Group reporting",
    href: "/app/tools/group",
    icon: "users",
    blurb: "Consolidated view across entities",
    roles: ["controller"],
    group: "control",
  },
  {
    id: "automations",
    label: "Automations",
    href: "/app/tools/automations",
    icon: "automation",
    blurb: "Rules, reminders and review of agent activity",
    roles: ["owner"],
    group: "control",
  },
  {
    id: "audit",
    label: "Audit",
    href: "/app/tools/audit",
    icon: "shield",
    blurb: "Auditor workspace — evidence and trail",
    roles: ["auditor"],
    group: "control",
  },
  {
    id: "documents",
    label: "Documents",
    href: "/app/tools/documents",
    icon: "document",
    blurb: "Source vault and extraction review",
    roles: ["owner", "accountant"],
    group: "records",
  },
  {
    id: "customers",
    label: "Customers",
    href: "/app/tools/customers",
    icon: "users",
    blurb: "People who pay you",
    roles: ["owner"],
    group: "people",
  },
  {
    id: "vendors",
    label: "Vendors",
    href: "/app/tools/vendors",
    icon: "users",
    blurb: "People you pay",
    roles: ["owner"],
    group: "people",
  },
];

export const TOOL_GROUPS: Array<{ id: ToolEntry["group"]; label: string }> = [
  { id: "money", label: "Money" },
  { id: "records", label: "Records" },
  { id: "control", label: "Control" },
  { id: "people", label: "People" },
];

/** v1 → v2 path redirects. Old deep links keep working by landing on the
 * v2 surface that owns the journey. */
export const LEGACY_REDIRECTS: Record<string, string> = {
  "/app/overview": "/app/home",
  "/app/inbox": "/app/tasks",
  "/app/copilot": "/app/ask",
  "/app/messages": "/app/ask/history",
  "/app/banking": "/app/money/bank",
  "/app/sales/invoices": "/app/money/incoming",
  "/app/accounting": "/app/tools/accounting",
  "/app/accounting/accounts": "/app/tools/accounting",
  "/app/inventory": "/app/tools/inventory",
  "/app/reports": "/app/tools/reports",
  "/app/documents": "/app/money/evidence",
  "/app/tools/documents": "/app/money/evidence",
  "/app/purchases/bills": "/app/money/bills",
  "/app/automations": "/app/tools/automations",
  "/app/sales/customers": "/app/tools/customers",
  "/app/purchases/vendors": "/app/tools/vendors",
};

const ALL_ENTRIES = [...DESTINATIONS, ...SECONDARY_ENTRIES, ...TOOL_ENTRIES];

export function isActive(path: string, href: string): boolean {
  return path === href || path.startsWith(`${href}/`);
}

/** The nav entry matching the current path (longest href wins). */
export function activeNavEntry(path: string): NavEntry | undefined {
  return ALL_ENTRIES.filter((item) => isActive(path, item.href)).sort(
    (a, b) => b.href.length - a.href.length,
  )[0];
}

/** The primary destination owning a path (for nav highlighting); expert
 * surfaces report "tools" so More-tools shows as active. */
export function activeDestination(path: string): string {
  const entry = activeNavEntry(path);
  if (!entry) return "home";
  if (DESTINATIONS.some((d) => d.id === entry.id)) return entry.id;
  if (entry.href.startsWith("/app/money")) return "money";
  if (entry.href.startsWith("/app/ask")) return "ask";
  return entry.id === "workspace" || entry.id === "settings" ? entry.id : "tools";
}
