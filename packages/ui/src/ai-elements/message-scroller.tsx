import { MessageScroller as Primitive } from "@shadcn/react/message-scroller";
import { ArrowDown } from "lucide-react";
import * as React from "react";

import { cn } from "../lib/utils";
import { Button } from "../primitives/button";

/** The thread keeps the reader's place while a reply streams. */
export const MessageScrollerProvider = Primitive.Provider;

export function MessageScroller({
  className,
  ...props
}: React.ComponentProps<typeof Primitive.Root>) {
  return (
    <Primitive.Root
      data-slot="message-scroller"
      className={cn("relative flex size-full min-h-0 flex-col overflow-hidden", className)}
      {...props}
    />
  );
}

export function MessageScrollerViewport({
  className,
  ...props
}: React.ComponentProps<typeof Primitive.Viewport>) {
  return (
    <Primitive.Viewport
      data-slot="message-scroller-viewport"
      className={cn("size-full min-h-0 min-w-0 overflow-y-auto overscroll-contain", className)}
      {...props}
    />
  );
}

export function MessageScrollerContent({
  className,
  ...props
}: React.ComponentProps<typeof Primitive.Content>) {
  return (
    <Primitive.Content
      data-slot="message-scroller-content"
      className={cn("flex h-max min-h-full flex-col gap-6", className)}
      {...props}
    />
  );
}

export function MessageScrollerItem({
  className,
  ...props
}: React.ComponentProps<typeof Primitive.Item>) {
  return (
    <Primitive.Item
      data-slot="message-scroller-item"
      className={cn("min-w-0 shrink-0", className)}
      {...props}
    />
  );
}

/** Jump back to the newest message; hidden while already there. */
export function MessageScrollerButton({ className }: { className?: string }) {
  return (
    <div className="pointer-events-none absolute inset-x-0 bottom-3 flex justify-center">
      <Primitive.Button
        direction="end"
        aria-label="Jump to latest"
        className={cn(
          "pointer-events-auto bg-surface transition-opacity duration-150",
          "data-[active=false]:pointer-events-none data-[active=false]:opacity-0",
          className,
        )}
        render={<Button variant="secondary" size="icon" />}
      >
        <ArrowDown aria-hidden="true" />
      </Primitive.Button>
    </div>
  );
}
