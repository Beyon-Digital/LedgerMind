//! Where the records of Done for you open on the web. The words and rules of the
//! rows are shared with the native app in `@finops/api-client`; only the
//! addresses are the web's own.

import {
  compensationRecord,
  openableRecord,
  type DoneForYouItem,
  type DoneForYouRecord,
} from "@finops/api-client";

/** Where a record lives, when a screen opens it. A discarded draft no longer
 * exists, so it has no link. */
export function recordHref(
  record: DoneForYouRecord | null,
  state?: DoneForYouItem["state"],
): string | null {
  const openable = openableRecord(record, state);
  if (!openable) return null;
  const id = encodeURIComponent(openable.id);
  switch (openable.kind) {
    case "journal":
      return `/app/tools/journal/${id}`;
    case "document":
      return `/app/money/invoices/${id}`;
    case "open_item":
      return "/app/money/incoming";
  }
}

/** The record an Undo or a separate reversal wrote, with the words for its link;
 * `null` when it has no screen of its own. */
export function compensationLink(
  item: Pick<DoneForYouItem, "undone" | "compensated" | "state">,
): { href: string; label: string } | null {
  const found = compensationRecord(item);
  if (!found) return null;
  const href = recordHref(found.record, item.state);
  return href ? { href, label: found.label } : null;
}
