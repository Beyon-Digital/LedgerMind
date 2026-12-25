import * as React from "react";

import type { IconName } from "@finops/icons";

import { cn } from "../lib/utils";
import { IconChip } from "./icon-visuals";
import { SuccessMark } from "./success-mark";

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
        "inline-flex items-center rounded-full border px-2 text-xs font-medium whitespace-nowrap",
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
      className={cn("motion-pulse rounded-md bg-surface-2", className)}
      {...props}
    />
  );
}

/** Empty state: an icon, one sentence and one action. No illustration. */
export function EmptyState({
  icon = "inbox",
  message,
  action,
  className,
}: {
  /** `null` leaves the picture out, for tight places such as the sidebar. */
  icon?: IconName | null;
  message: string;
  action?: React.ReactNode;
  className?: string;
}) {
  return (
    <div data-slot="empty-state" className={cn("flex flex-col items-start gap-3 py-6", className)}>
      {icon ? <IconChip icon={icon} size="lg" /> : null}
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

/**
 * The end of a flow (ADR-0013): a success mark, the title, one line of detail and
 * the next step. Left aligned and calm; the mark is the only moving part. Put an
 * exact amount in `amount` as already formatted text, never animated.
 */
export function CompletionHero({
  title,
  detail,
  amount,
  primary,
  secondary,
  as: Heading = "h2",
  className,
}: {
  title: string;
  detail?: string;
  amount?: React.ReactNode;
  /** The one next action. */
  primary?: React.ReactNode;
  secondary?: React.ReactNode;
  as?: "h1" | "h2";
  className?: string;
}) {
  return (
    <section
      role="status"
      data-slot="completion-hero"
      className={cn("flex flex-col items-start gap-4 py-6", className)}
    >
      <SuccessMark size="hero" />
      <div className="flex flex-col gap-1">
        <Heading className="m-0 text-2xl font-semibold text-text">{title}</Heading>
        {detail ? <p className="m-0 text-base text-text-2">{detail}</p> : null}
      </div>
      {amount ? (
        <div className="text-xl font-semibold whitespace-nowrap tabular-nums text-text">
          {amount}
        </div>
      ) : null}
      {primary || secondary ? (
        <div className="flex flex-wrap items-center gap-3">
          {primary}
          {secondary}
        </div>
      ) : null}
    </section>
  );
}
