import * as React from "react";

import { cn } from "../lib/utils";

/** A quiet line in the thread: a status, a note about how it started. */
export function Marker({ className, ...props }: React.ComponentProps<"div">) {
  return (
    <div
      data-slot="marker"
      className={cn("flex w-full min-w-0 items-center gap-2 text-sm text-text-2", className)}
      {...props}
    />
  );
}

export function MarkerIcon({ className, ...props }: React.ComponentProps<"span">) {
  return (
    <span
      data-slot="marker-icon"
      aria-hidden="true"
      className={cn("flex size-4 shrink-0 [&_svg]:size-4 [&_svg]:stroke-icon", className)}
      {...props}
    />
  );
}

export function MarkerContent({ className, ...props }: React.ComponentProps<"span">) {
  return (
    <span data-slot="marker-content" className={cn("min-w-0 break-words", className)} {...props} />
  );
}
