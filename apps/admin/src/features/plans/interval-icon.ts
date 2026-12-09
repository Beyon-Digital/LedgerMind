import { CalendarDays, CalendarRange, type LucideIcon } from "lucide-react";

import type { PriceInterval } from "@/lib/types";

/** The picture for a billing interval. The word is always shown beside it. */
export function intervalIcon(interval: PriceInterval): LucideIcon {
  return interval === "YEAR" ? CalendarRange : CalendarDays;
}
