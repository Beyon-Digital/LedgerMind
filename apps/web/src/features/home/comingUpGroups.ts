//! Coming up: how the server's dated items read as groups of days. Pure.

import type { ComingUpItem } from "@finops/api-client";

/** The heading of a day's group: "Overdue" is a group of its own, so it never
 * rests on a colour. A calendar date is read as a date, not an instant, so no
 * time zone can move it. */
export function dayHeading(item: Pick<ComingUpItem, "date" | "overdue">): string {
  if (item.overdue) return "Overdue";
  const day = new Date(`${item.date}T00:00:00Z`);
  if (Number.isNaN(day.getTime())) return item.date;
  return day.toLocaleDateString("en-US", {
    weekday: "short",
    month: "short",
    day: "numeric",
    timeZone: "UTC",
  });
}

/** The items in the order the server sent, grouped by consecutive heading. */
export function groupByDay(
  items: readonly ComingUpItem[],
): Array<{ heading: string; items: ComingUpItem[] }> {
  const groups: Array<{ heading: string; items: ComingUpItem[] }> = [];
  for (const item of items) {
    const heading = dayHeading(item);
    const last = groups.at(-1);
    if (last && last.heading === heading) last.items.push(item);
    else groups.push({ heading, items: [item] });
  }
  return groups;
}
