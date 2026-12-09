import { ChevronRight } from "../icons";
import { Collapsible } from "radix-ui";
import * as React from "react";

import { cn } from "../lib/utils";
import { Badge } from "../primitives/feedback";
import { TraceIcon, type TraceStatus } from "./trace";

/** A tool call as a card: what was used and on what, how it went, and, opened,
 * what it was given and what came back. */
export function Tool({ className, ...props }: React.ComponentProps<typeof Collapsible.Root>) {
  return (
    <Collapsible.Root
      data-slot="tool"
      className={cn(
        "flex w-full min-w-0 flex-col overflow-hidden rounded-card border border-border bg-surface",
        className,
      )}
      {...props}
    />
  );
}

const TONES: Record<TraceStatus, "neutral" | "success" | "danger"> = {
  running: "neutral",
  waiting: "neutral",
  done: "success",
  error: "danger",
  denied: "neutral",
};

export function ToolHeader({
  icon,
  title,
  description,
  status,
  statusWords,
  className,
  ...props
}: Omit<React.ComponentProps<typeof Collapsible.Trigger>, "title"> & {
  /** A decorative tile; the title names the tool. */
  icon: React.ReactNode;
  title: React.ReactNode;
  /** What it was used on, on one line. */
  description?: React.ReactNode;
  status: TraceStatus;
  /** The status in words: never a shape or colour alone. */
  statusWords: string;
}) {
  return (
    <Collapsible.Trigger
      data-slot="tool-header"
      className={cn(
        "group/tool m-0 flex w-full min-w-0 cursor-pointer items-center gap-3 border-0",
        "bg-transparent p-3 text-left text-text hover:bg-surface-2",
        className,
      )}
      {...props}
    >
      {icon}
      <span className="flex min-w-0 flex-1 flex-col">
        <span className="truncate text-sm font-medium">{title}</span>
        {description ? <span className="truncate text-xs text-text-2">{description}</span> : null}
      </span>
      <Badge tone={TONES[status]} className="shrink-0 gap-1">
        <TraceIcon status={status} />
        {statusWords}
      </Badge>
      <ChevronRight
        aria-hidden="true"
        className="size-4 shrink-0 stroke-icon text-text-3 transition-transform duration-150 group-data-[state=open]/tool:rotate-90"
      />
    </Collapsible.Trigger>
  );
}

export function ToolContent({ className, ...props }: React.ComponentProps<"div">) {
  return (
    <Collapsible.Content data-slot="tool-content" className="min-w-0">
      <div
        className={cn("flex min-w-0 flex-col gap-3 border-t border-border p-3", className)}
        {...props}
      />
    </Collapsible.Content>
  );
}

/** One labelled part of a call: its input, its result or its error. */
export function ToolSection({
  label,
  className,
  children,
  ...props
}: React.ComponentProps<"div"> & { label: string }) {
  return (
    <div
      data-slot="tool-section"
      className={cn("flex min-w-0 flex-col gap-1", className)}
      {...props}
    >
      <span className="text-xs font-medium text-text-2">{label}</span>
      {children}
    </div>
  );
}

/** Text a tool was given or returned. It is untrusted, so it is only ever text. */
export function ToolText({ className, ...props }: React.ComponentProps<"pre">) {
  return (
    <pre
      data-slot="tool-text"
      className={cn(
        "m-0 max-h-list overflow-auto rounded-lg bg-surface-2 p-3 text-xs break-all whitespace-pre-wrap",
        className,
      )}
      {...props}
    />
  );
}
