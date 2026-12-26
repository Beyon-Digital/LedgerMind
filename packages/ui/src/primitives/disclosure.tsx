import { ChevronRight } from "../icons";
import { Collapsible } from "radix-ui";
import * as React from "react";

import { cn } from "../lib/utils";

export interface DisclosureProps {
  /** What is behind it, as a short noun: "More details", "Filters". */
  summary: string;
  children: React.ReactNode;
  defaultOpen?: boolean;
  className?: string;
}

/**
 * The rest of a form or a screen, one tap away. It keeps what most people never
 * need out of the way without removing it: a person who does sees the same
 * fields. Closed content is not rendered, so keep its values in the parent.
 */
export function Disclosure({
  summary,
  children,
  defaultOpen = false,
  className,
}: DisclosureProps): React.JSX.Element {
  return (
    <Collapsible.Root
      defaultOpen={defaultOpen}
      data-slot="disclosure"
      className={cn("flex flex-col gap-3", className)}
    >
      <Collapsible.Trigger
        data-slot="disclosure-trigger"
        className="group/disclosure flex min-h-8 w-fit cursor-pointer items-center gap-1 rounded-md border-0 bg-transparent p-0 text-left text-sm font-medium text-text-2 hover:text-text pointer-coarse:min-h-11"
      >
        <ChevronRight
          aria-hidden="true"
          className="size-4 shrink-0 stroke-icon transition-transform duration-150 group-data-[state=open]/disclosure:rotate-90"
        />
        {summary}
      </Collapsible.Trigger>
      <Collapsible.Content className="flex flex-col gap-3">{children}</Collapsible.Content>
    </Collapsible.Root>
  );
}
