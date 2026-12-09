import { Dialog as DialogPrimitive } from "radix-ui";
import * as React from "react";

import { cn } from "../lib/utils";
import { X } from "../icons";
import { Button } from "./button";

export const Sheet = DialogPrimitive.Root;
export const SheetTrigger = DialogPrimitive.Trigger;

/** How far a finger must travel down to close the sheet. */
const SWIPE_CLOSE_PX = 60;

export interface SheetContentProps
  extends Omit<React.ComponentPropsWithoutRef<typeof DialogPrimitive.Content>, "title"> {
  /** The sheet's heading and accessible name. */
  title: string;
  /** Shows a Close button beside the title. */
  closable?: boolean;
  /** Called by a downward swipe from the top of the sheet. */
  onSwipeClose?: () => void;
}

/**
 * A panel that slides up from the bottom edge over a scrim, for a phone's
 * choices. Esc, the scrim and a downward swipe close it; focus is trapped while
 * open and returns afterwards (Radix).
 */
export const SheetContent = React.forwardRef<
  React.ComponentRef<typeof DialogPrimitive.Content>,
  SheetContentProps
>(function SheetContent(
  { title, closable, onSwipeClose, className, children, onTouchStart, onTouchEnd, ...props },
  ref,
) {
  const start = React.useRef<{ x: number; y: number } | null>(null);
  const body = React.useRef<HTMLDivElement>(null);
  return (
    <DialogPrimitive.Portal>
      <DialogPrimitive.Overlay
        data-slot="sheet-overlay"
        className="motion-fade-in fixed inset-0 z-50 bg-scrim"
      />
      <DialogPrimitive.Content
        ref={ref}
        data-slot="sheet-content"
        aria-describedby={undefined}
        className={cn(
          "motion-sheet-up max-h-sheet fixed inset-x-0 bottom-0 z-50 flex flex-col",
          "rounded-t-card border-0 border-t border-border bg-surface text-text shadow-overlay",
          className,
        )}
        onTouchStart={(event) => {
          onTouchStart?.(event);
          const touch = event.touches[0];
          // A drag that starts in scrolled content is a scroll, not a dismissal.
          const scrolled = (body.current?.scrollTop ?? 0) > 0;
          start.current = touch && !scrolled ? { x: touch.clientX, y: touch.clientY } : null;
        }}
        onTouchEnd={(event) => {
          onTouchEnd?.(event);
          const from = start.current;
          const touch = event.changedTouches[0];
          start.current = null;
          if (!from || !touch) return;
          const dy = touch.clientY - from.y;
          if (dy > SWIPE_CLOSE_PX && Math.abs(touch.clientX - from.x) < dy) onSwipeClose?.();
        }}
        {...props}
      >
        <span
          aria-hidden="true"
          className="mx-auto mt-2 h-1 w-10 shrink-0 rounded-full bg-border-strong"
        />
        <div className="flex shrink-0 items-center justify-between gap-3 px-4 pb-1 pt-3">
          <DialogPrimitive.Title className="m-0 text-lg font-semibold">
            {title}
          </DialogPrimitive.Title>
          {closable ? (
            <DialogPrimitive.Close asChild>
              <Button variant="ghost" size="icon" aria-label="Close" className="-mr-2 shrink-0">
                <X />
              </Button>
            </DialogPrimitive.Close>
          ) : null}
        </div>
        <div ref={body} className="pb-safe min-h-0 overflow-y-auto px-4">
          {children}
        </div>
      </DialogPrimitive.Content>
    </DialogPrimitive.Portal>
  );
});
