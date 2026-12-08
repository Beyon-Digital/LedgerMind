//! The menu's rows, shared by the wide sidebar and the phone's Menu. In the
//! sidebar a section is a link and the current one lists its pages; in the
//! phone's Menu a section with pages opens in place, so any page is two taps.

import { useState } from "react";
import { ChevronDown } from "lucide-react";
import { Icon } from "@finops/ui";
import type { IconName } from "@finops/icons";

import { Link } from "../lib/router";
import type { Place, Section } from "./nav";

/** A row: labels are full strength and icons quieter; the open screen is marked
 * by its fill and weight as well as the accent on its icon. */
export function rowClass(current: boolean, touch: boolean): string {
  return [
    "flex w-full shrink-0 items-center gap-3 rounded-md border-0 px-3 text-left text-sm text-text",
    touch ? "h-11" : "h-9",
    current ? "bg-surface-2 font-medium" : "bg-transparent",
  ].join(" ");
}

function RowIcon({ name, current }: { name: IconName; current: boolean }): React.JSX.Element {
  return <Icon name={name} size={18} className={current ? "text-accent" : "text-text-2"} />;
}

export function NavLink({
  section,
  current,
  marked = current,
  count = 0,
  touch = false,
  onNavigate,
}: {
  section: Section;
  /** The open screen belongs here. */
  current: boolean;
  /** Draw the fill; off when one of its pages carries it instead. */
  marked?: boolean;
  /** Items waiting, shown as a badge. */
  count?: number;
  touch?: boolean;
  onNavigate?: () => void;
}): React.JSX.Element {
  return (
    <Link
      href={section.href}
      onClick={onNavigate}
      data-slot="drawer-row"
      aria-current={current ? (marked ? "page" : "true") : undefined}
      className={rowClass(marked, touch)}
    >
      <RowIcon name={section.icon} current={current} />
      <span className="min-w-0 flex-1 truncate">{section.label}</span>
      {count > 0 ? (
        <>
          <span
            aria-hidden="true"
            className="rounded-full bg-accent px-2 text-xs font-medium tabular-nums text-accent-fg"
          >
            {count}
          </span>
          <span className="sr-only">{`, ${count} waiting`}</span>
        </>
      ) : null}
    </Link>
  );
}

function Pages({
  section,
  place,
  touch,
  onNavigate,
}: {
  section: Section;
  place: Place | null;
  touch: boolean;
  onNavigate?: () => void;
}): React.JSX.Element {
  return (
    <ul aria-label={section.label} className="flex flex-col gap-1">
      {section.pages.map((page) => {
        const current = place?.page?.href === page.href;
        return (
          <li key={page.href} className="pl-8">
            <Link
              href={page.href}
              onClick={onNavigate}
              data-slot="drawer-row"
              aria-current={current ? "page" : undefined}
              className={rowClass(current, touch)}
            >
              <span className="min-w-0 truncate">{page.label}</span>
            </Link>
          </li>
        );
      })}
    </ul>
  );
}

export function SectionNav({
  sections,
  place,
  touch = false,
  onNavigate,
}: {
  sections: Section[];
  place: Place | null;
  /** The phone's Menu. */
  touch?: boolean;
  onNavigate?: () => void;
}): React.JSX.Element {
  const here = place?.section.id;
  // Which section the phone's Menu has open; the current one to begin with.
  const [open, setOpen] = useState<string | null>(here ?? null);
  return (
    <>
      {sections.map((section) => {
        const current = here === section.id;
        const nested = section.pages.length > 1;
        if (!touch || !nested) {
          return (
            <div key={section.id} className="flex flex-col gap-1">
              <NavLink
                section={section}
                current={current}
                marked={current && !(nested && place?.page)}
                touch={touch}
                onNavigate={onNavigate}
              />
              {current && nested ? (
                <Pages section={section} place={place} touch={touch} onNavigate={onNavigate} />
              ) : null}
            </div>
          );
        }
        const expanded = open === section.id;
        return (
          <div key={section.id} className="flex flex-col gap-1">
            <button
              type="button"
              data-slot="drawer-row"
              aria-expanded={expanded}
              className={rowClass(false, true)}
              onClick={() => setOpen(expanded ? null : section.id)}
            >
              <RowIcon name={section.icon} current={current} />
              <span className="min-w-0 flex-1 truncate">{section.label}</span>
              <ChevronDown
                aria-hidden="true"
                className={`size-4 stroke-icon text-text-2${expanded ? " rotate-180" : ""}`}
              />
            </button>
            {expanded ? (
              <Pages section={section} place={place} touch onNavigate={onNavigate} />
            ) : null}
          </div>
        );
      })}
    </>
  );
}
