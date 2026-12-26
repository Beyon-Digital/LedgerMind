//! The list of a person's workspaces, used by the switcher and by the page a
//! sign-in lands on. With a handful it is a plain list. From `SEARCH_FROM`
//! workspaces it gains a search box and pinning, and shows pinned and recently
//! opened ones first.

import { useMemo, useState } from "react";
import type { TenantMapping } from "@finops/api-client";
import { Star } from "@finops/ui/icons";
import { Badge, Button, EmptyState, IconChip, Input } from "@finops/ui/primitives";

import {
  SEARCH_FROM,
  orderWorkspaces,
  pinnedWorkspaces,
  recentWorkspaces,
  recordOpened,
  togglePinned,
  workspaceLabel,
} from "../../lib/workspace-order";
import { initialsOf, roleLabel } from "../settings/team-roles";

export function WorkspacePicker({
  mappings,
  current,
  onChoose,
}: {
  mappings: readonly TenantMapping[];
  /** The workspace that is open now, if any. */
  current?: string | null;
  onChoose: (tenantId: string) => void;
}): React.JSX.Element {
  const [query, setQuery] = useState("");
  const [pinned, setPinned] = useState(pinnedWorkspaces);
  // Read once: the order must not move under the pointer after a choice.
  const [recent] = useState(recentWorkspaces);
  const many = mappings.length >= SEARCH_FROM;
  const ordered = useMemo(
    () => orderWorkspaces(mappings, many ? { query, pinned, recent } : {}),
    [mappings, many, query, pinned, recent],
  );

  return (
    <div className="flex flex-col gap-3">
      {many ? (
        <Input
          type="search"
          aria-label="Search workspaces"
          placeholder="Search"
          value={query}
          onChange={(event) => setQuery(event.target.value)}
        />
      ) : null}
      {ordered.length === 0 ? (
        <EmptyState icon={null} message="No workspace matches." className="py-3" />
      ) : (
        <ul className="m-0 flex list-none flex-col p-0">
          {ordered.map((mapping) => {
            const label = workspaceLabel(mapping);
            const isPinned = pinned.includes(mapping.tenant_id);
            return (
              <li key={mapping.tenant_id} className="flex items-center border-b border-border">
                <Button
                  variant="ghost"
                  className="h-12 min-w-0 flex-1 justify-start gap-3"
                  onClick={() => {
                    recordOpened(mapping.tenant_id);
                    onChoose(mapping.tenant_id);
                  }}
                >
                  <IconChip initials={initialsOf(label)} size="sm" />
                  <span className="min-w-0 flex-1 truncate text-left">{label}</span>
                  {mapping.role ? (
                    <span className="text-xs text-text-2">{roleLabel(mapping.role)}</span>
                  ) : null}
                  {mapping.tenant_id === current ? <Badge>Current</Badge> : null}
                </Button>
                {many ? (
                  <Button
                    variant="ghost"
                    size="icon"
                    aria-pressed={isPinned}
                    aria-label={isPinned ? `Unpin ${label}` : `Pin ${label}`}
                    title={isPinned ? "Unpin" : "Pin"}
                    onClick={() => setPinned(togglePinned(mapping.tenant_id))}
                  >
                    <Star aria-hidden="true" className={isPinned ? "text-accent" : "text-text-3"} />
                  </Button>
                ) : null}
              </li>
            );
          })}
        </ul>
      )}
    </div>
  );
}
