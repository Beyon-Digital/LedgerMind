//! Where the records named by Needs you, Done for you, Coming up and the AI
//! activity log open in the native app. The server names a record by kind
//! (`href_kind`); the screen that opens it is the client's business, so a kind
//! with no native screen has no link rather than a guessed one.

import {
  openableRecord,
  type DoneForYouItem,
  type DoneForYouRecord,
  type NeedOpen,
} from "@finops/api-client";

/** The route an underlying record opens, by the kind the server names; `null`
 * when no screen opens it. */
export function openRoute(open: NeedOpen | null): string | null {
  if (!open) return null;
  const id = open.id ? encodeURIComponent(open.id) : null;
  switch (open.href_kind) {
    case "bill":
      return id ? `/money/bills/${id}` : "/money/bills";
    case "invoice":
      return id ? `/money/invoices/${id}` : "/money/incoming";
    case "party":
      return "/purchases/vendors";
    case "conversation":
      return id ? `/ask?conversation=${id}` : null;
    case "payment_approval":
      return id ? `/payments/approve?intent=${id}` : "/payments";
    case "expense_claims":
      return "/tools/expense";
    case "procurement":
      return "/procurement";
    case "period_close":
      return "/close";
    case "journal":
      return "/journal";
    case "bank":
    case "bank_account":
      return "/banking";
    case "evidence":
      return "/money/evidence";
    case "work_item":
      return "/audit";
    default:
      return null;
  }
}

/** Where a record an AI write produced lives. A discarded draft no longer
 * exists, so it has no link. */
export function recordRoute(
  record: DoneForYouRecord | null,
  state?: DoneForYouItem["state"],
): string | null {
  const openable = openableRecord(record, state);
  if (!openable) return null;
  const id = encodeURIComponent(openable.id);
  switch (openable.kind) {
    case "journal":
      return `/journal/${id}`;
    case "document":
      return `/money/invoices/${id}`;
    case "open_item":
      return "/money/incoming";
  }
}
