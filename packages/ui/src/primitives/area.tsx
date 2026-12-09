import * as React from "react";
import type { AreaName } from "@finops/design-tokens";
import type { IconName } from "@finops/icons";

import { Icon } from "../components/icon";
import { cn } from "../lib/utils";

/** The gradient of each area (ADR-0017). Written out in full so Tailwind finds
 * every class. */
export const areaClass: Record<AreaName, string> = {
  sales: "bg-area-sales",
  purchases: "bg-area-purchases",
  banking: "bg-area-banking",
  items: "bg-area-items",
  reports: "bg-area-reports",
  accounting: "bg-area-accounting",
  tax: "bg-area-tax",
  contacts: "bg-area-contacts",
  settings: "bg-area-settings",
  today: "bg-area-today",
};

const TILE_SIZES = {
  sm: { box: "size-6 rounded-md", icon: 16 },
  md: { box: "size-8 rounded-md", icon: 20 },
  lg: { box: "size-11 rounded-lg", icon: 24 },
} as const;

/** A white icon on its area's colour. Decorative: the words beside it name it. */
export function AreaTile({
  icon,
  area,
  size = "md",
  className,
}: {
  icon: IconName;
  area: AreaName;
  size?: keyof typeof TILE_SIZES;
  className?: string;
}): React.JSX.Element {
  const shape = TILE_SIZES[size];
  return (
    <span
      data-slot="area-tile"
      data-area={area}
      aria-hidden="true"
      className={cn(
        "inline-flex shrink-0 items-center justify-center text-on-area",
        shape.box,
        areaClass[area],
        className,
      )}
    >
      <Icon name={icon} size={shape.icon} />
    </span>
  );
}
