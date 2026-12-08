import { CircleX } from "lucide-react";
import * as React from "react";

import { cn } from "../lib/utils";
import { SuccessMark } from "../primitives/success-mark";

/**
 * A write that is waiting for a person, or, once `decided`, the answer they gave.
 * An approval takes a success border and a drawn mark; a rejection stays neutral
 * with a plain icon and no bounce (ADR-0013).
 */
export function Confirmation({
  decided,
  className,
  ...props
}: React.ComponentProps<"section"> & { decided?: "approved" | "rejected" }) {
  return (
    <section
      data-slot="confirmation"
      data-decided={decided}
      className={cn(
        "flex w-full min-w-0 flex-col gap-3 rounded-lg border bg-surface p-4 transition-colors duration-150 ease-out",
        decided === "approved" ? "border-success" : "border-border-strong",
        className,
      )}
      {...props}
    />
  );
}

/** The mark for a decided confirmation: drawn check for approved, plain x for rejected. */
export function ConfirmationOutcomeMark({ decided }: { decided: "approved" | "rejected" }) {
  return decided === "approved" ? (
    <SuccessMark />
  ) : (
    <CircleX aria-hidden="true" className="size-5 shrink-0 stroke-icon text-text-2" />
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
