import { Progress as ProgressPrimitive } from "radix-ui";
import * as React from "react";

import { cn } from "../lib/utils";

export interface ProgressProps
  extends Omit<
    React.ComponentPropsWithoutRef<typeof ProgressPrimitive.Root>,
    "value" | "max" | "getValueLabel" | "children"
  > {
  /** How far along, from 0 to `max`. Values outside the range are held to it. */
  value: number;
  /** The value that means done. Default 100. */
  max?: number;
  /**
   * What a screen reader says for the value, for example "3 of 12 filed".
   * Default: the whole percentage ("25%").
   */
  valueText?: string;
}

/**
 * A determinate progress bar (Radix `progressbar`): the fill's length is the
 * share done, and the value is also given as text to assistive tech. Name it
 * with `aria-label` or `aria-labelledby`. Any figure shown beside it is the
 * caller's static text; only the bar moves.
 */
export const Progress = React.forwardRef<
  React.ComponentRef<typeof ProgressPrimitive.Root>,
  ProgressProps
>(function Progress({ value, max = 100, valueText, className, ...props }, ref) {
  const top = Number.isFinite(max) && max > 0 ? max : 100;
  const held = Number.isFinite(value) ? Math.min(Math.max(value, 0), top) : 0;
  const percent = (held / top) * 100;
  return (
    <ProgressPrimitive.Root
      ref={ref}
      data-slot="progress"
      value={held}
      max={top}
      getValueLabel={() => valueText ?? `${Math.round(percent)}%`}
      className={cn("relative h-2 w-full overflow-hidden rounded-full bg-surface-2", className)}
      {...props}
    >
      <ProgressPrimitive.Indicator
        data-slot="progress-indicator"
        className="motion-progress block h-full w-full rounded-full bg-accent"
        // The one dynamic length in the kit: a share of the track, set as a
        // transform so it never causes layout.
        style={{ transform: `translateX(-${100 - percent}%)` }}
      />
    </ProgressPrimitive.Root>
  );
});
