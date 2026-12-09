import * as React from "react";

import { cn } from "../lib/utils";

/** The composer shell: attachments above, the textarea, tools below. The focus
 * outline is drawn on this group (see the web app's spec-guard.css). */
export function PromptInput({ className, ...props }: React.ComponentProps<"form">) {
  return (
    <form
      data-slot="input-group"
      className={cn(
        "flex w-full min-w-0 flex-col rounded-control border border-border-strong bg-surface",
        className,
      )}
      {...props}
    />
  );
}

export function PromptInputTextarea({ className, ...props }: React.ComponentProps<"textarea">) {
  return (
    <textarea
      data-slot="input-group-control"
      className={cn(
        "block w-full min-w-0 resize-none border-0 bg-transparent px-4 pt-3 pb-2 text-base text-text",
        "placeholder:text-text-3 disabled:opacity-50",
        className,
      )}
      {...props}
    />
  );
}

/** Chips and notes above the textarea. */
export function PromptInputHeader({ className, ...props }: React.ComponentProps<"div">) {
  return (
    <div
      data-slot="input-group-header"
      className={cn("flex min-w-0 flex-col gap-2 px-3 pt-3", className)}
      {...props}
    />
  );
}

/** Tools on the left, send on the right. */
export function PromptInputFooter({ className, ...props }: React.ComponentProps<"div">) {
  return (
    <div
      data-slot="input-group-footer"
      className={cn("flex min-w-0 flex-wrap items-center gap-2 px-2 pb-2", className)}
      {...props}
    />
  );
}
