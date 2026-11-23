import { Popover as PopoverPrimitive } from "radix-ui";
import * as React from "react";

import { cn } from "../lib/utils";

export const Popover = PopoverPrimitive.Root;
export const PopoverTrigger = PopoverPrimitive.Trigger;
export const PopoverAnchor = PopoverPrimitive.Anchor;
export const PopoverClose = PopoverPrimitive.Close;

export type PopoverContentProps = React.ComponentPropsWithoutRef<typeof PopoverPrimitive.Content>;

/**
 * Popover per the shared specification: surface, 1px border, radius 12 and the
 * overlay shadow (an overlay is the one place a shadow is allowed). Esc closes
 * it and focus returns to the trigger (Radix). The caller names it with
 * `aria-label` or `aria-labelledby`; padding is the caller's, so a list can run
 * edge to edge.
 */
export const PopoverContent = React.forwardRef<
  React.ComponentRef<typeof PopoverPrimitive.Content>,
  PopoverContentProps
>(function PopoverContent({ className, align = "end", sideOffset = 8, ...props }, ref) {
  return (
    <PopoverPrimitive.Portal>
      <PopoverPrimitive.Content
        ref={ref}
        data-slot="popover-content"
        align={align}
        sideOffset={sideOffset}
        collisionPadding={16}
        className={cn(
          "motion-fade-in z-50 w-popover overflow-hidden rounded-lg border border-border bg-surface text-text shadow-overlay",
          className,
        )}
        {...props}
      />
    </PopoverPrimitive.Portal>
  );
});
