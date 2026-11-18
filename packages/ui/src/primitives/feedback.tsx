import * as React from "react";

import { cn } from "../lib/utils";

/** Status badge: full radius, xs/500. Never colour alone: always carries text. */
export function Badge({
  tone = "neutral",
  className,
  ...props
}: React.ComponentPropsWithoutRef<"span"> & { tone?: "neutral" | "success" | "danger" }) {
  const tones = {
    neutral: "border-border-strong text-text-2",
    success: "border-success text-success",
    danger: "border-danger text-danger",
  } as const;
  return (
    <span
      data-slot="badge"
      className={cn(
        "inline-flex items-center rounded-full border px-2 text-xs font-medium",
        tones[tone],
        className,
      )}
      {...props}
    />
  );
}

/** Loading placeholder in surface-2, matching the final layout. */
export function Skeleton({ className, ...props }: React.ComponentPropsWithoutRef<"div">) {
  return (
    <div
      data-slot="skeleton"
      aria-hidden="true"
      className={cn("rounded-md bg-surface-2", className)}
      {...props}
    />
  );
}

/** Empty state: one sentence and one action. No illustration. */
export function EmptyState({
  message,
  action,
  className,
}: {
  message: string;
  action?: React.ReactNode;
  className?: string;
}) {
  return (
    <div data-slot="empty-state" className={cn("flex flex-col items-start gap-3 py-6", className)}>
      <p className="text-base text-text-2">{message}</p>
      {action}
    </div>
  );
}

/** Inline, specific error with a recovery action. Never a full-page banner. */
export function InlineError({
  message,
  action,
  className,
}: {
  message: string;
  action?: React.ReactNode;
  className?: string;
}) {
  return (
    <div
      role="alert"
      data-slot="inline-error"
      className={cn("flex flex-wrap items-center gap-3 text-sm text-danger", className)}
    >
      <span>{message}</span>
      {action}
    </div>
  );
}
