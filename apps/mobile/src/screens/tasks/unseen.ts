//! Pure helpers of the Tasks tab badge (AI-first surface, requirements 8.1, 8.2
//! and 9.3).

import type { NeedItem } from "@finops/api-client";

/** The number on the tab: the count as text, capped so it stays one short word. */
export function countLabel(count: number): string {
  return count > 99 ? "99+" : String(count);
}

/** The accessible name of the Tasks tab, with the count in words. */
export function tasksTabName(count: number): string {
  return count > 0 ? `Tasks, ${count} new` : "Tasks";
}

/** Was this item created after the cursor? A person who never looked has no
 * cursor, so everything is new. */
export function isUnseen(
  item: Pick<NeedItem, "created_at">,
  seenThrough: string | null,
): boolean {
  if (seenThrough === null) return true;
  const created = Date.parse(item.created_at);
  const seen = Date.parse(seenThrough);
  if (Number.isNaN(created) || Number.isNaN(seen)) return false;
  return created > seen;
}
