import * as React from "react";

import { cn } from "../lib/utils";

/** One turn. `align="end"` is the person's own message. */
export function Message({
  className,
  align = "start",
  ...props
}: React.ComponentProps<"div"> & { align?: "start" | "end" }) {
  return (
    <div
      data-slot="message"
      data-align={align}
      className={cn(
        "group/message flex w-full min-w-0 gap-2 data-[align=end]:flex-row-reverse",
        className,
      )}
      {...props}
    />
  );
}

export function MessageContent({ className, ...props }: React.ComponentProps<"div">) {
  return (
    <div
      data-slot="message-content"
      className={cn(
        "flex w-full min-w-0 flex-col items-start gap-2 break-words",
        "group-data-[align=end]/message:items-end",
        className,
      )}
      {...props}
    />
  );
}

export function MessageFooter({ className, ...props }: React.ComponentProps<"div">) {
  return (
    <div
      data-slot="message-footer"
      className={cn("flex min-w-0 flex-wrap items-center gap-2 text-xs text-text-3", className)}
      {...props}
    />
  );
}
