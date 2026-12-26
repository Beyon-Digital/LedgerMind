import { ArrowLeft, ArrowRight } from "../icons";
import * as React from "react";

import { cn } from "../lib/utils";
import { Button } from "./button";

export interface PaginationProps
  extends Omit<React.ComponentPropsWithoutRef<"nav">, "children" | "aria-busy"> {
  /** There is a page before this one. */
  hasPrevious: boolean;
  /** There is a page after this one. */
  hasNext: boolean;
  onPrevious: () => void;
  onNext: () => void;
  /** A page is being fetched: neither button answers until it arrives. */
  pending?: boolean;
  previousLabel?: string;
  nextLabel?: string;
  /** Shown between the buttons as given, for example the range on screen. */
  children?: React.ReactNode;
}

/**
 * Previous and Next for a list that pages by cursor (there are no page
 * numbers to show). A button with nowhere to go is `aria-disabled`, not
 * removed or `disabled`, so the pair keeps its place and the keyboard keeps its
 * focus on the last page.
 */
export const Pagination = React.forwardRef<HTMLElement, PaginationProps>(function Pagination(
  {
    hasPrevious,
    hasNext,
    onPrevious,
    onNext,
    pending = false,
    previousLabel = "Previous",
    nextLabel = "Next",
    className,
    children,
    "aria-label": ariaLabel = "Pagination",
    ...props
  },
  ref,
) {
  const previousOff = !hasPrevious || pending;
  const nextOff = !hasNext || pending;
  return (
    <nav
      ref={ref}
      data-slot="pagination"
      aria-label={ariaLabel}
      aria-busy={pending || undefined}
      className={cn("flex items-center justify-between gap-3", className)}
      {...props}
    >
      <Button
        aria-disabled={previousOff || undefined}
        className="aria-disabled:opacity-50"
        onClick={() => {
          if (!previousOff) onPrevious();
        }}
      >
        <ArrowLeft aria-hidden="true" />
        {previousLabel}
      </Button>
      {children ? <div className="min-w-0 text-sm tabular-nums text-text-2">{children}</div> : null}
      <Button
        aria-disabled={nextOff || undefined}
        className="aria-disabled:opacity-50"
        onClick={() => {
          if (!nextOff) onNext();
        }}
      >
        {nextLabel}
        <ArrowRight aria-hidden="true" />
      </Button>
    </nav>
  );
});

export interface PaginationLoadMoreProps {
  /** There are more rows to fetch. When false nothing is rendered. */
  hasMore: boolean;
  onLoadMore: () => void;
  /** The next rows are being fetched: the button waits and keeps its width. */
  pending?: boolean;
  label?: string;
  className?: string;
}

/** The other way to page by cursor: one button under the list that adds to it. */
export function PaginationLoadMore({
  hasMore,
  onLoadMore,
  pending = false,
  label = "Load more",
  className,
}: PaginationLoadMoreProps) {
  if (!hasMore) return null;
  return (
    <div data-slot="pagination-load-more" className={cn("flex justify-center", className)}>
      <Button pending={pending} onClick={onLoadMore}>
        {label}
      </Button>
    </div>
  );
}
