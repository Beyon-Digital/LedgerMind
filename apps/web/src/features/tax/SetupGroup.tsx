//! One collapsible group of Tax setup: its name, a one-line state, and the
//! rest behind it. Closed content stays mounted, so a half-filled form survives.

import { useId } from "react";
import { ChevronRight } from "@finops/ui/icons";
import type { IconName } from "@finops/icons";
import { IconChip } from "@finops/ui/primitives";

export function SetupGroup({
  icon,
  title,
  summary,
  aside,
  open,
  onToggle,
  children,
}: {
  icon: IconName;
  title: string;
  summary: string;
  /** A badge that stays visible while the group is closed. */
  aside?: React.ReactNode;
  open: boolean;
  onToggle: () => void;
  children: React.ReactNode;
}): React.JSX.Element {
  const id = useId();
  return (
    <section className="min-w-0 rounded-card border border-border bg-surface p-4">
      <div className="relative flex flex-wrap items-center gap-3">
        <IconChip icon={icon} size="sm" />
        <div className="min-w-0 flex-1">
          <h2 className="m-0 text-base font-semibold text-text">
            <button
              type="button"
              aria-expanded={open}
              aria-controls={id}
              aria-describedby={`${id}-summary`}
              onClick={onToggle}
              // The pseudo-element stretches the target over the whole header row.
              className="cursor-pointer border-0 bg-transparent p-0 text-left text-base font-semibold text-text after:absolute after:inset-0"
            >
              {title}
            </button>
          </h2>
          <p id={`${id}-summary`} className="m-0 text-sm text-text-2">
            {summary}
          </p>
        </div>
        {aside}
        <ChevronRight
          aria-hidden="true"
          className={
            open
              ? "size-4 shrink-0 rotate-90 stroke-icon text-text-2"
              : "size-4 shrink-0 stroke-icon text-text-2"
          }
        />
      </div>
      <div id={id} hidden={!open} className="pt-4">
        {children}
      </div>
    </section>
  );
}
