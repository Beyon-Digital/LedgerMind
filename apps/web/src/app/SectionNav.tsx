//! The menu's rows, shared by the wide sidebar and the phone's Menu. In the
//! sidebar a section is a link and the current one lists its pages; in the
//! phone's Menu a section with pages opens in place, so any page is two taps.

import { useState } from "react";
import { ChevronDown } from "@finops/ui/icons";
import type { AreaName } from "@finops/design-tokens";
import { AreaTile } from "@finops/ui/primitives";

import { Link } from "../lib/router";
import type { Place, Section, SectionId } from "./nav";

/** A row: its section's colour, then its name. The open screen is marked by the
 * row's fill and weight. */
export function rowClass(current: boolean, touch: boolean): string {
  return [
    "flex w-full shrink-0 items-center gap-3 rounded-md border-0 px-3 text-left text-sm text-text",
    touch ? "h-11" : "h-9",
    current ? "bg-surface-2 font-medium" : "bg-transparent",
  ].join(" ");
}

/** The colour of each place (ADR-0017). */
const AREAS: Record<SectionId, AreaName> = {
  clients: "today",
  home: "today",
  sales: "sales",
  purchases: "purchases",
  banking: "banking",
  items: "items",
  reports: "reports",
  accounting: "accounting",
  tax: "tax",
  contacts: "contacts",
  copilot: "today",
  inbox: "tax",
  settings: "settings",
};

function RowIcon({ section, touch }: { section: Section; touch: boolean }): React.JSX.Element {
  return <AreaTile icon={section.icon} area={AREAS[section.id]} size={touch ? "md" : "sm"} />;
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
      <RowIcon section={section} touch={touch} />
      {/* Weight marks the open section even when one of its pages has the fill. */}
      <span className={`min-w-0 flex-1 truncate${current ? " font-semibold" : ""}`}>
        {section.label}
      </span>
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
          // Under the section's name, past its tile.
          <li key={page.href} className={touch ? "pl-11" : "pl-9"}>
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
              <RowIcon section={section} touch />
              <span className={`min-w-0 flex-1 truncate${current ? " font-semibold" : ""}`}>
                {section.label}
              </span>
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
