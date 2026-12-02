import * as React from "react";

import { cn } from "../lib/utils";

/** A write that is waiting for a person. */
export function Confirmation({ className, ...props }: React.ComponentProps<"section">) {
  return (
    <section
      data-slot="confirmation"
      className={cn(
        "flex w-full min-w-0 flex-col gap-3 rounded-lg border border-border-strong bg-surface p-4",
        className,
      )}
      {...props}
    />
  );
}

export function ConfirmationTitle({ className, ...props }: React.ComponentProps<"p">) {
  return (
    <p
      data-slot="confirmation-title"
      className={cn("flex items-center gap-2 text-sm font-medium text-text", className)}
      {...props}
    />
  );
}

export function ConfirmationDescription({ className, ...props }: React.ComponentProps<"p">) {
  return (
    <p
      data-slot="confirmation-description"
      className={cn("text-sm text-text-2", className)}
      {...props}
    />
  );
}

export function ConfirmationActions({ className, ...props }: React.ComponentProps<"div">) {
  return (
    <div
      data-slot="confirmation-actions"
      className={cn("flex flex-wrap items-center gap-2", className)}
      {...props}
    />
  );
}
