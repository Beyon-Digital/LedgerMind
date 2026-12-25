import { Tooltip as TooltipPrimitive } from "radix-ui";
import * as React from "react";

import { cn } from "../lib/utils";

const InProvider = React.createContext(false);

export type TooltipProviderProps = React.ComponentPropsWithoutRef<typeof TooltipPrimitive.Provider>;

/**
 * Shares one open delay between every tooltip under it, so moving along a row
 * of header actions shows the next one at once. Mount it near the app root; a
 * `Tooltip` outside any provider brings its own.
 */
export function TooltipProvider({
  delayDuration = 400,
  skipDelayDuration = 300,
  ...props
}: TooltipProviderProps) {
  return (
    <InProvider.Provider value={true}>
      <TooltipPrimitive.Provider
        delayDuration={delayDuration}
        skipDelayDuration={skipDelayDuration}
        {...props}
      />
    </InProvider.Provider>
  );
}

export type TooltipProps = React.ComponentPropsWithoutRef<typeof TooltipPrimitive.Root>;

/**
 * A short name for a control, shown on hover and on keyboard focus (Radix); Esc
 * hides it. It describes the trigger and never replaces its name: an icon-only
 * button still needs its own `aria-label`. Nothing a person must read or click
 * goes in a tooltip.
 */
export function Tooltip(props: TooltipProps) {
  const inProvider = React.useContext(InProvider);
  const root = <TooltipPrimitive.Root {...props} />;
  return inProvider ? root : <TooltipProvider>{root}</TooltipProvider>;
}

export const TooltipTrigger = TooltipPrimitive.Trigger;

export type TooltipContentProps = React.ComponentPropsWithoutRef<typeof TooltipPrimitive.Content>;

/** The label: xs/500 on the overlay surface, 8px from its trigger. */
export const TooltipContent = React.forwardRef<
  React.ComponentRef<typeof TooltipPrimitive.Content>,
  TooltipContentProps
>(function TooltipContent({ className, sideOffset = 8, ...props }, ref) {
  return (
    <TooltipPrimitive.Portal>
      <TooltipPrimitive.Content
        ref={ref}
        data-slot="tooltip-content"
        sideOffset={sideOffset}
        collisionPadding={8}
        className={cn(
          "motion-drop-in z-50 max-w-menu rounded-md border border-border bg-surface px-2 py-1 text-xs font-medium text-text shadow-overlay",
          className,
        )}
        {...props}
      />
    </TooltipPrimitive.Portal>
  );
});
