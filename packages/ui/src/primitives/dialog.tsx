import { X } from "../icons";
import { Dialog as DialogPrimitive } from "radix-ui";
import * as React from "react";

import { cn } from "../lib/utils";
import { Button } from "./button";

export const Dialog = DialogPrimitive.Root;
export const DialogTrigger = DialogPrimitive.Trigger;
export const DialogClose = DialogPrimitive.Close;

export interface DialogContentProps
  extends Omit<React.ComponentPropsWithoutRef<typeof DialogPrimitive.Content>, "title"> {
  /** Title, xl/600. Also the dialog's accessible name. */
  title: string;
  /** One sentence under the title. */
  description?: string;
  /** Footer actions, right aligned. One primary action only. */
  footer?: React.ReactNode;
  size?: "sm" | "md" | "lg";
}

const widths = { sm: "max-w-sm", md: "max-w-md", lg: "max-w-lg" } as const;

/**
 * Modal per the shared specification: surface, radius 12, overlay shadow, 40%
 * scrim, Esc closes, focus trapped (Radix). Never nest a modal in a modal.
 */
export const DialogContent = React.forwardRef<
  React.ComponentRef<typeof DialogPrimitive.Content>,
  DialogContentProps
>(function DialogContent(
  { title, description, footer, size = "md", className, children, ...props },
  ref,
) {
  return (
    <DialogPrimitive.Portal>
      <DialogPrimitive.Overlay
        data-slot="dialog-overlay"
        className="motion-fade-in fixed inset-0 z-50 bg-scrim"
      />
      <DialogPrimitive.Content
        ref={ref}
        data-slot="dialog-content"
        aria-describedby={description ? undefined : undefined}
        className={cn(
          "motion-pop-in fixed left-1/2 top-1/2 z-50 flex max-h-dialog w-dialog -translate-x-1/2 -translate-y-1/2 flex-col gap-4",
          // The dialog scrolls, so nothing in it shrinks: a part with its own
          // sideways scroll would otherwise be squeezed to no height.
          "*:shrink-0 overflow-y-auto rounded-card border border-border bg-surface p-6 shadow-overlay",
          widths[size],
          className,
        )}
        {...props}
      >
        <div className="flex items-start justify-between gap-4">
          <div className="flex flex-col gap-1">
            <DialogPrimitive.Title className="text-xl font-semibold text-text">
              {title}
            </DialogPrimitive.Title>
            {description ? (
              <DialogPrimitive.Description className="text-sm text-text-2">
                {description}
              </DialogPrimitive.Description>
            ) : null}
          </div>
          <DialogPrimitive.Close asChild>
            <Button variant="ghost" size="icon" aria-label="Close" className="-mr-2 -mt-2 shrink-0">
              <X />
            </Button>
          </DialogPrimitive.Close>
        </div>
        {children}
        {footer ? (
          // Sticky so the actions stay reachable when a long form scrolls on a
          // phone. No negative margin: sticky insets by the dialog's padding, so
          // a negative bottom margin pulled the footer up over the content. The
          // strip after it covers that padding, where the form would show through.
          <div className="sticky bottom-0 flex flex-wrap justify-end gap-2 bg-surface pt-2 after:absolute after:inset-x-0 after:top-full after:h-6 after:bg-surface">
            {footer}
          </div>
        ) : null}
      </DialogPrimitive.Content>
    </DialogPrimitive.Portal>
  );
});
