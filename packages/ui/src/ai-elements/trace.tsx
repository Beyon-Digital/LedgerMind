import { ChevronRight, CircleAlert, CircleCheck, CircleSlash, LoaderCircle } from "lucide-react";
import { Collapsible } from "radix-ui";
import * as React from "react";

import { cn } from "../lib/utils";

/** An agent step: one quiet line, closed by default, opening to its detail. */
export function Trace({ className, ...props }: React.ComponentProps<"div">) {
  return (
    <div
      data-slot="trace"
      className={cn("flex w-full min-w-0 flex-col gap-1", className)}
      {...props}
    />
  );
}

export function TraceCollapsible({
  className,
  ...props
}: React.ComponentProps<typeof Collapsible.Root>) {
  return (
    <Collapsible.Root
      data-slot="trace-collapsible"
      className={cn("flex w-full min-w-0 flex-col", className)}
      {...props}
    />
  );
}

export function TraceCollapsibleTrigger({
  className,
  children,
  ...props
}: React.ComponentProps<typeof Collapsible.Trigger>) {
  return (
    <Collapsible.Trigger
      data-slot="trace-trigger"
      className={cn(
        "group/trace flex min-h-8 w-fit max-w-full cursor-pointer items-center gap-2 rounded-md",
        "border-0 bg-transparent p-0 text-left text-sm text-text-2 hover:text-text pointer-coarse:min-h-11",
        className,
      )}
      {...props}
    >
      {children}
      <ChevronRight
        aria-hidden="true"
        className="size-4 shrink-0 stroke-icon transition-transform duration-150 group-data-[state=open]/trace:rotate-90"
      />
    </Collapsible.Trigger>
  );
}

export function TraceCollapsibleContent({
  className,
  ...props
}: React.ComponentProps<typeof Collapsible.Content>) {
  return (
    <Collapsible.Content data-slot="trace-content" className="min-w-0">
      <div
        className={cn(
          "mt-1 ml-2 flex min-w-0 flex-col gap-1 border-l border-border pl-4 text-sm text-text-2",
          className,
        )}
        {...props}
      />
    </Collapsible.Content>
  );
}

export type TraceStatus = "running" | "done" | "error" | "denied" | "waiting";

const STATUS_ICON = {
  running: LoaderCircle,
  done: CircleCheck,
  error: CircleAlert,
  denied: CircleSlash,
  waiting: CircleAlert,
} as const;

/**
 * Status icon. Always paired with words: never colour or shape alone. A step
 * that finishes while you watch settles its check with a light spring
 * (ADR-0013); rows that load already done stay still.
 */
export function TraceIcon({ status }: { status: TraceStatus }) {
  const Glyph = STATUS_ICON[status];
  const previous = React.useRef(status);
  const justFinished = status === "done" && previous.current === "running";
  React.useEffect(() => {
    previous.current = status;
  }, [status]);
  return (
    <span data-slot="trace-icon" aria-hidden="true" className="flex size-4 shrink-0">
      <Glyph
        key={status}
        className={cn(
          "size-4 stroke-icon",
          status === "running" && "motion-spin",
          status === "done" && "text-success",
          justFinished && "motion-mark-lively",
          status === "error" && "text-danger",
        )}
      />
    </span>
  );
}

export function TraceTitle({ className, ...props }: React.ComponentProps<"span">) {
  return <span data-slot="trace-title" className={cn("min-w-0 truncate", className)} {...props} />;
}

export function TraceDescription({ className, ...props }: React.ComponentProps<"span">) {
  return (
    <span
      data-slot="trace-description"
      className={cn("shrink-0 text-text-3", className)}
      {...props}
    />
  );
}
