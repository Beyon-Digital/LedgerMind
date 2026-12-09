import * as React from "react";

import { cn } from "../lib/utils";

/**
 * A ring and a check that draw themselves, then settle with a spring (ADR-0013).
 * `inline` is for a button or a row (light overshoot); `hero` is for a
 * completion page and nothing else. Decorative: the words next to it carry the
 * meaning, so status is never colour alone.
 */
export function SuccessMark({
  size = "inline",
  className,
}: {
  size?: "inline" | "hero";
  className?: string;
}): React.JSX.Element {
  return (
    <svg
      data-slot="success-mark"
      aria-hidden="true"
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeLinecap="round"
      strokeLinejoin="round"
      className={cn(
        "shrink-0 stroke-icon text-success",
        size === "hero" ? "motion-mark-celebrate size-12" : "motion-mark-lively size-5",
        className,
      )}
    >
      <circle cx="12" cy="12" r="10" className="motion-draw-ring" />
      <path d="M7.5 12.5l3 3 6-7" className="motion-draw-check" />
    </svg>
  );
}
