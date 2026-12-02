//! Where Back goes. A screen is either a top level one (a tab or a sidebar
//! entry, with nothing above it) or it sits under a parent, which is where Back
//! lands when there is no earlier screen in this app to return to.

import { DESTINATIONS } from "./nav";

/** The phone's bottom tabs: the only screens without a Back button there. */
const PHONE_ROOTS = DESTINATIONS.slice(0, 4).map((entry) => entry.href);

/** What the wide sidebar links straight to. */
const SIDEBAR_ROOTS = [
  ...DESTINATIONS.map((entry) => entry.href),
  "/app/tools",
  "/app/tools/accounting",
  "/app/money/evidence",
  "/app/money/bank",
  "/app/tools/reports",
];

/** Parents that the address alone does not give. The first match wins. */
const PARENTS: [RegExp, (match: RegExpMatchArray) => string][] = [
  [/^\/app\/ask(\/.*)?$/, () => "/app/ask"],
  [/^\/app\/money\/invoices\/new$/, () => "/app/money/incoming"],
  [/^\/app\/money\/invoices\/([^/]+)\/[^/]+$/, (m) => `/app/money/invoices/${m[1]}`],
  [/^\/app\/money\/(invoices|receipts)(\/.*)?$/, () => "/app/money/incoming"],
  [/^\/app\/money\/bills\/new$/, () => "/app/money/bills"],
  [/^\/app\/money\/bills\/([^/]+)\/[^/]+$/, (m) => `/app/money/bills/${m[1]}`],
  [/^\/app\/money\/bills\/[^/]+$/, () => "/app/money/bills"],
  [/^\/app\/money\/(documents|evidence)\/.+$/, () => "/app/money/evidence"],
  [/^\/app\/money\/bank\/.+$/, () => "/app/money/bank"],
  [/^\/app\/(money|tools)\/payments\/.+$/, () => "/app/money/payments"],
  [/^\/app\/money\/.+$/, () => "/app/money"],
  // The journal is opened from Accounting.
  [/^\/app\/tools\/journal$/, () => "/app/tools/accounting"],
  [/^\/app\/tools\/accounting\/.+$/, () => "/app/tools/accounting"],
  [/^\/app\/tools\/expense\/.+$/, () => "/app/tools/expenses"],
  [/^\/app\/tools\/expense$/, () => "/app/tools/expenses"],
  [
    /^\/app\/tools\/(inventory|customers|vendors|journal|sales|purchases)\/.+$/,
    (m) => `/app/tools/${m[1]}`,
  ],
  [/^\/app\/tools\/.+$/, () => "/app/tools"],
];

export function parentScreen(path: string, search = ""): string {
  const query = new URLSearchParams(search);
  // A bank match belongs to the reconciliation session in its address.
  const session = query.get("session");
  if (session && path.startsWith("/app/money/bank/")) {
    return `/app/money/bank?session=${encodeURIComponent(session)}`;
  }
  if (session && path === "/app/money/bank") return "/app/money/bank";
  // A recovery screen is told where the person was.
  if (path.startsWith("/app/recovery/")) {
    const from = query.get("back");
    if (from?.startsWith("/app/")) return from;
  }
  for (const [pattern, parent] of PARENTS) {
    const match = path.match(pattern);
    if (match) return parent(match);
  }
  return "/app/home";
}

/** Whether the screen shows a Back button. On a phone only the four tabs do not;
 * an open conversation counts as a screen of its own. */
export function showsBack(path: string, search: string, compact: boolean): boolean {
  if (path === "/app/ask") return new URLSearchParams(search).has("conversation");
  // An open reconciliation session is a screen under Bank activity.
  if (path === "/app/money/bank" && new URLSearchParams(search).has("session")) return true;
  return !(compact ? PHONE_ROOTS : SIDEBAR_ROOTS).includes(path);
}
