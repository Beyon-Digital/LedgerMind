//! Pure helpers of the notifications control (requirements 8.1 and 8.2).

import type { NeedItem } from "@finops/api-client";

/** The number shown beside the bell: the count as text, capped so it stays one
 * short word. */
export function countLabel(count: number): string {
  return count > 99 ? "99+" : String(count);
}

/** The accessible name of the control, with the count in words. */
export function bellName(count: number): string {
  return count > 0 ? `Notifications, ${count} new` : "Notifications";
}

/** What assistive technology is told, politely, when the count changes. */
export function announcement(count: number): string {
  if (count === 0) return "No new notifications";
  return count === 1 ? "1 new notification" : `${count} new notifications`;
}

/** Was this item created after the cursor? A person who never looked has no
 * cursor, so everything is new. */
export function isUnseen(item: NeedItem, seenThrough: string | null): boolean {
  if (seenThrough === null) return true;
  const created = Date.parse(item.created_at);
  const seen = Date.parse(seenThrough);
  if (Number.isNaN(created) || Number.isNaN(seen)) return false;
  return created > seen;
}

/** Where a notification opens: its record when the screen exists, otherwise the
 * Tasks list, where the row waits. */
export function needItemHref(item: NeedItem): string {
  const open = item.open;
  if (open) {
    const id = open.id ? encodeURIComponent(open.id) : null;
    switch (open.href_kind) {
      case "bill":
        if (id) return `/app/money/bills/${id}`;
        break;
      case "conversation":
        if (id) return `/app/ask?conversation=${id}`;
        break;
      case "expense_claims":
        return "/app/tools/expenses";
      case "procurement":
        return "/app/tools/procurement";
      case "period_close":
        return "/app/tools/close";
    }
  }
  return "/app/tasks";
}
