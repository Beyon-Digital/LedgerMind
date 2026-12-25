//! Where Back goes. A screen is either one the menu links to, or it sits under
//! one, which is where Back lands when there is no earlier screen in this app to
//! return to. The menu table in `nav.ts` says which is which.

import { COPILOT, HOME, INBOX, MENU_PATHS, placeOf } from "./nav";

/** The phone's bottom bar: the only screens without a Back button there. */
const PHONE_ROOTS = [HOME.href, INBOX.href, COPILOT.href];

/** Deeper chains the menu table alone does not give. The first match wins. */
const PARENTS: [RegExp, (match: RegExpMatchArray) => string][] = [
  [/^\/app\/money\/invoices\/(?!new\/)([^/]+)\/[^/]+$/, (m) => `/app/money/invoices/${m[1]}`],
  [/^\/app\/sales\/quotes\/(?!new\/)([^/]+)\/[^/]+$/, (m) => `/app/sales/quotes/${m[1]}`],
  [/^\/app\/money\/bills\/([^/]+)\/[^/]+$/, (m) => `/app/money/bills/${m[1]}`],
  [/^\/app\/money\/bank\/(match|matched)$/, () => "/app/money/bank"],
  [/^\/app\/tools\/journal\/.+$/, () => "/app/tools/journal"],
  [/^\/app\/tools\/tax\/returns\/.+$/, () => "/app/tools/tax"],
  [/^\/app\/setup\/import\/.+$/, () => "/app/setup/import"],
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
  const place = placeOf(path, search);
  if (!place) return HOME.href;
  if (!place.exact) return place.page?.href ?? place.section.href;
  // A section's other pages go up to its first; that one goes up to Home.
  const first = place.section.pages[0]?.href;
  return first && first !== place.page?.href ? first : HOME.href;
}

/** Whether the screen shows a Back button. On a phone only the bottom bar's
 * screens do not; an open conversation counts as a screen of its own. */
export function showsBack(path: string, search: string, compact: boolean): boolean {
  if (path === COPILOT.href) return new URLSearchParams(search).has("conversation");
  // An open reconciliation session is a screen under Banking.
  if (path === "/app/money/bank" && new URLSearchParams(search).has("session")) return true;
  return compact ? !PHONE_ROOTS.includes(path) : !MENU_PATHS.has(path);
}
