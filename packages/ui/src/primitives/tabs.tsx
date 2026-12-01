import { Tabs as TabsPrimitive } from "radix-ui";
import * as React from "react";

import { cn } from "../lib/utils";

/** Radix Tabs: arrow keys move between tabs, and only the open panel is rendered. */
export const Tabs = TabsPrimitive.Root;

/** The row of tab triggers, on one 1px divider. Give it an `aria-label`. */
export const TabsList = React.forwardRef<
  React.ComponentRef<typeof TabsPrimitive.List>,
  React.ComponentPropsWithoutRef<typeof TabsPrimitive.List>
>(function TabsList({ className, ...props }, ref) {
  return (
    <TabsPrimitive.List
      ref={ref}
      data-slot="tabs-list"
      // A row wider than its screen scrolls sideways; labels never wrap. The 1px
      // bottom padding holds the open tab's overlap so the scroll box does not clip it.
      className={cn(
        "flex gap-6 overflow-x-auto overflow-y-hidden border-b border-border pb-px",
        className,
      )}
      {...props}
    />
  );
});

/**
 * One tab: 40px tall, sm/500 text. The open tab is marked by the accent rule
 * under it and full-strength text, so state is never colour alone.
 */
export const TabsTrigger = React.forwardRef<
  React.ComponentRef<typeof TabsPrimitive.Trigger>,
  React.ComponentPropsWithoutRef<typeof TabsPrimitive.Trigger>
>(function TabsTrigger({ className, ...props }, ref) {
  return (
    <TabsPrimitive.Trigger
      ref={ref}
      data-slot="tabs-trigger"
      className={cn(
        // Tailwind preflight is not loaded, so a button keeps the browser's own
        // border and padding unless every side is set: only the bottom rule shows.
        "-mb-px inline-flex h-10 shrink-0 items-center whitespace-nowrap border-0 border-b-2 border-transparent px-1 py-0",
        "bg-transparent text-sm font-medium text-text-2 transition-colors duration-150 ease-out",
        "hover:text-text data-[state=active]:border-accent data-[state=active]:text-text",
        "disabled:pointer-events-none disabled:opacity-50",
        className,
      )}
      {...props}
    />
  );
});

export const TabsContent = React.forwardRef<
  React.ComponentRef<typeof TabsPrimitive.Content>,
  React.ComponentPropsWithoutRef<typeof TabsPrimitive.Content>
>(function TabsContent({ className, ...props }, ref) {
  return (
    <TabsPrimitive.Content
      ref={ref}
      data-slot="tabs-content"
      className={cn("flex flex-col gap-4", className)}
      {...props}
    />
  );
});
