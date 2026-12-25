//! Pure helpers of the notifications control (requirements 8.1 and 8.2).

import type { NeedItem, NeedOpen } from "@finops/api-client";

import { returnRoute } from "../features/gst-returns/api";
import { settingsHref } from "./nav";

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

/** Where an underlying record lives, by the kind the server names; `null` when
 * no screen opens it. `ownerId` is the id of the row itself, which a payment
 * approval's page also needs. */
export function openHref(open: NeedOpen | null, ownerId?: string): string | null {
  if (!open) return null;
  const id = open.id ? encodeURIComponent(open.id) : null;
  switch (open.href_kind) {
    case "bill":
      return id ? `/app/money/bills/${id}` : "/app/money/bills";
    case "invoice":
      return id ? `/app/money/invoices/${id}` : "/app/money/incoming";
    case "party":
      return id ? `/app/tools/vendors/${id}` : null;
    case "conversation":
      return id ? `/app/ask?conversation=${id}` : null;
    case "payment_approval":
      return id
        ? `/app/money/payments/approve?intent=${id}${ownerId ? `&approval=${encodeURIComponent(ownerId)}` : ""}`
        : null;
    case "expense_claims":
      return "/app/tools/expenses";
    case "purchase_order":
      return id ? `/app/tools/purchases/${id}` : "/app/tools/purchases";
    case "procurement":
      return "/app/tools/purchases";
    case "period_close":
      return "/app/tools/close";
    case "journal":
      return "/app/tools/journal";
    case "bank":
    case "bank_account":
      return "/app/money/bank";
    case "evidence":
      return "/app/money/evidence";
    case "tax_return":
      // Named by our own reader, as an address (`gst-returns/tasks.ts`).
      return open.id && returnRoute(open.id) ? open.id : null;
    case "work_item":
      return settingsHref("audit");
    default:
      return null;
  }
}

/** Where a notification opens: its record when the screen exists, otherwise the
 * Tasks list, where the row waits. */
export function needItemHref(item: NeedItem): string {
  return openHref(item.open, item.id) ?? "/app/tasks";
}
