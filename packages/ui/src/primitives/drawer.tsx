import { X } from "lucide-react";
import { Dialog as DialogPrimitive } from "radix-ui";
import * as React from "react";

import { cn } from "../lib/utils";
import { Button } from "./button";

export const Drawer = DialogPrimitive.Root;
export const DrawerClose = DialogPrimitive.Close;

/** How far a finger must travel towards the edge to close the drawer. */
const SWIPE_CLOSE_PX = 60;

export interface DrawerContentProps
  extends Omit<React.ComponentPropsWithoutRef<typeof DialogPrimitive.Content>, "title"> {
  /** The drawer's accessible name. */
  title: string;
  /** Drawn beside the close button, in place of the visible title. */
  header?: React.ReactNode;
  onSwipeClose?: () => void;
}

/**
 * A side drawer from the left edge: slides in over a 40% scrim and slides back
 * out. Esc, the scrim, the close button and a swipe towards the edge close it;
 * focus is trapped while open and returns afterwards (Radix).
 */
export const DrawerContent = React.forwardRef<
  React.ComponentRef<typeof DialogPrimitive.Content>,
  DrawerContentProps
>(function DrawerContent(
  {
    title,
    header,
    onSwipeClose,
    className,
    children,
    onTouchStart,
    onTouchEnd,
    onOpenAutoFocus,
    onCloseAutoFocus,
    ...props
  },
  ref,
) {
  const start = React.useRef<{ x: number; y: number } | null>(null);
  // Radix returns focus to its own Trigger only; a drawer opened by state has
  // none, so remember what had focus.
  const opener = React.useRef<Element | null>(null);
  return (
    <DialogPrimitive.Portal>
      <DialogPrimitive.Overlay
        data-slot="drawer-overlay"
        className="motion-fade-in fixed inset-0 z-50 bg-scrim"
      />
      <DialogPrimitive.Content
        ref={ref}
        data-slot="drawer-content"
        aria-describedby={undefined}
        className={cn(
          "motion-drawer-left fixed inset-y-0 left-0 z-50 flex w-drawer flex-col",
          "border-0 border-r border-border bg-surface text-text shadow-overlay",
          className,
        )}
        onOpenAutoFocus={(event) => {
          opener.current = document.activeElement;
          onOpenAutoFocus?.(event);
        }}
        onCloseAutoFocus={(event) => {
          onCloseAutoFocus?.(event);
          if (event.defaultPrevented) return;
          event.preventDefault();
          // Something opened from the drawer (search, a dialog) keeps its focus.
          const held = document.activeElement;
          if (held && held !== document.body) return;
          if (opener.current instanceof HTMLElement && opener.current.isConnected)
            opener.current.focus();
        }}
        onTouchStart={(event) => {
          onTouchStart?.(event);
          const touch = event.touches[0];
          start.current = touch ? { x: touch.clientX, y: touch.clientY } : null;
        }}
        onTouchEnd={(event) => {
          onTouchEnd?.(event);
          const from = start.current;
          const touch = event.changedTouches[0];
          start.current = null;
          if (!from || !touch) return;
          const dx = touch.clientX - from.x;
          // A mostly vertical drag is a scroll, not a dismissal.
          if (dx < -SWIPE_CLOSE_PX && Math.abs(touch.clientY - from.y) < -dx) onSwipeClose?.();
        }}
        {...props}
      >
        <div className="flex min-h-12 shrink-0 items-center justify-between gap-3 border-b border-border py-1 pl-4 pr-2">
          <DialogPrimitive.Title className={header ? "lm-sr-only" : "text-lg font-semibold"}>
            {title}
          </DialogPrimitive.Title>
          {header}
          <DialogPrimitive.Close asChild>
            <Button variant="ghost" size="icon" aria-label="Close navigation" className="ml-auto">
              <X />
            </Button>
          </DialogPrimitive.Close>
        </div>
        {children}
      </DialogPrimitive.Content>
    </DialogPrimitive.Portal>
  );
});
