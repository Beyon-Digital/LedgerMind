//! The phone's Menu: search, the same sections as the sidebar, then the
//! workspace and Settings.

import { ChevronsUpDown, Search } from "lucide-react";
import { Avatar } from "@finops/ui";

import { SETTINGS, type Place, type Section } from "./nav";
import { NavLink, rowClass, SectionNav } from "./SectionNav";

export function DrawerMenu({
  workspaceLabel,
  sections,
  place,
  onSwitchWorkspace,
  onSearch,
  onNavigate,
}: {
  workspaceLabel: string;
  sections: Section[];
  place: Place | null;
  onSwitchWorkspace: () => void;
  onSearch: () => void;
  /** A link was followed: the drawer closes. */
  onNavigate: () => void;
}): React.JSX.Element {
  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto p-3">
        <button
          type="button"
          data-slot="drawer-row"
          className={rowClass(false, true)}
          onClick={onSearch}
        >
          <Search aria-hidden="true" className="size-5 stroke-icon text-text-2" />
          <span>Search</span>
        </button>
        <nav aria-label="Primary" className="flex flex-col gap-1 border-t border-border pt-3">
          <SectionNav sections={sections} place={place} touch onNavigate={onNavigate} />
        </nav>
      </div>

      <div className="flex shrink-0 flex-col gap-1 border-t border-border p-3 pb-safe">
        <button
          type="button"
          data-slot="drawer-row"
          aria-label="Switch workspace"
          className={rowClass(false, true)}
          onClick={onSwitchWorkspace}
        >
          <Avatar initials={workspaceLabel.slice(0, 2).toUpperCase()} size="sm" />
          <span className="min-w-0 flex-1 truncate font-medium text-text">{workspaceLabel}</span>
          <ChevronsUpDown aria-hidden="true" className="size-4 stroke-icon text-text-2" />
        </button>
        <NavLink
          section={SETTINGS}
          current={place?.section.id === SETTINGS.id}
          touch
          onNavigate={onNavigate}
        />
      </div>
    </div>
  );
}
