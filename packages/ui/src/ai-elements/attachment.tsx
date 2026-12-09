import { X } from "../icons";
import * as React from "react";

import { cn } from "../lib/utils";
import { Button } from "../primitives/button";

/** A file or record attached to a message. */
export function Attachment({ className, ...props }: React.ComponentProps<"li">) {
  return (
    <li
      data-slot="attachment"
      className={cn(
        "flex min-h-10 min-w-0 max-w-full items-center gap-2 rounded-control border border-border bg-surface pl-3",
        className,
      )}
      {...props}
    />
  );
}

export function AttachmentGroup({ className, ...props }: React.ComponentProps<"ul">) {
  return (
    <ul
      data-slot="attachment-group"
      className={cn("flex min-w-0 flex-wrap gap-2", className)}
      {...props}
    />
  );
}

export function AttachmentMedia({ className, ...props }: React.ComponentProps<"span">) {
  return (
    <span
      data-slot="attachment-media"
      aria-hidden="true"
      className={cn("flex shrink-0 text-text-2 [&_svg]:size-4 [&_svg]:stroke-icon", className)}
      {...props}
    />
  );
}

export function AttachmentTitle({ className, ...props }: React.ComponentProps<"span">) {
  return (
    <span
      data-slot="attachment-title"
      className={cn("min-w-0 truncate text-sm text-text", className)}
      {...props}
    />
  );
}

export function AttachmentDescription({ className, ...props }: React.ComponentProps<"span">) {
  return (
    <span
      data-slot="attachment-description"
      className={cn("shrink-0 text-xs text-text-3", className)}
      {...props}
    />
  );
}

export function AttachmentRemove({
  label,
  ...props
}: Omit<React.ComponentProps<typeof Button>, "children" | "size" | "variant"> & {
  label: string;
}) {
  return (
    <Button variant="ghost" size="icon" aria-label={label} {...props}>
      <X aria-hidden="true" />
    </Button>
  );
}
