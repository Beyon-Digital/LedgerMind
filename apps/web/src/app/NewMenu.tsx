//! "+ New": start anything from any screen, grouped as accounting apps group it.
//! The three the person uses most are repeated first.

import { useMemo, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import {
  AreaTile,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuTrigger,
  Sheet,
  SheetContent,
  SheetTrigger,
  type DropdownMenuContentProps,
} from "@finops/ui/primitives";

import {
  frequentNew,
  NEW_GROUPS,
  NEW_ITEMS,
  newTarget,
  type NewItem,
} from "../lib/adaptive/actions";
import { screenKey } from "../lib/adaptive/screens";
import { readMemory, recordVisit } from "../lib/adaptive/store";
import { getDeniedOperations } from "../lib/preferences";
import { stale, workspaceKeys } from "../lib/query";
import { currentPath, navigate } from "../lib/router";
import { useActiveTenant } from "../lib/ui-hooks";
import { useViewport } from "./viewport";

const ROW =
  "flex w-full cursor-pointer items-center gap-3 rounded-lg border-0 bg-transparent px-1 py-2 text-left text-text hover:bg-surface-2";

export function NewMenu({
  children,
  side = "bottom",
  align = "start",
}: {
  /** The control that opens it: one element that takes a ref and its props. */
  children: React.ReactElement;
  side?: DropdownMenuContentProps["side"];
  align?: DropdownMenuContentProps["align"];
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const { compact } = useViewport();
  const [open, setOpen] = useState(false);
  const denied = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "denied-operations"],
    staleTime: stale.tenants,
    enabled: open,
    queryFn: ({ signal }) => getDeniedOperations({ signal }),
  });
  const allowed = NEW_ITEMS.filter(
    (entry) => !entry.operation || !denied.data?.has(entry.operation),
  );
  // Read when the menu opens, so no row moves under the pointer.
  const visits = useMemo(() => (open ? readMemory(tenant).visits : []), [open, tenant]);
  const groups = [
    { id: "frequent", label: "Frequent", items: frequentNew(allowed, visits) },
    ...NEW_GROUPS.map((group) => ({
      ...group,
      items: allowed.filter((entry) => entry.group === group.id),
    })),
  ].filter((group) => group.items.length > 0);

  const choose = (entry: NewItem) => {
    // A form is remembered when its screen opens; the rest are remembered here.
    if (!entry.form) recordVisit(tenant, newTarget(entry), screenKey(currentPath()));
    setOpen(false);
    navigate(entry.href);
  };

  // A phone gets the choices as one list in a sheet from the bottom.
  if (compact) {
    return (
      <Sheet open={open} onOpenChange={setOpen}>
        <SheetTrigger asChild>{children}</SheetTrigger>
        <SheetContent
          title="New"
          closable
          className="font-spec"
          onSwipeClose={() => setOpen(false)}
        >
          {groups.map((group) => (
            <section
              key={group.id}
              role="group"
              aria-label={group.label}
              className="mt-3 rounded-card border border-border bg-surface p-3"
            >
              <h3 className="m-0 px-1 pb-1 text-base font-semibold text-text">{group.label}</h3>
              <ul className="m-0 flex list-none flex-col p-0">
                {group.items.map((entry) => (
                  <li key={entry.id}>
                    <button
                      type="button"
                      data-slot="tool-tile"
                      className={ROW}
                      onClick={() => choose(entry)}
                    >
                      <AreaTile icon={entry.icon} area={entry.area} size="lg" />
                      <span className="text-base font-semibold">{entry.label}</span>
                    </button>
                  </li>
                ))}
              </ul>
            </section>
          ))}
        </SheetContent>
      </Sheet>
    );
  }

  return (
    <DropdownMenu open={open} onOpenChange={setOpen}>
      <DropdownMenuTrigger asChild>{children}</DropdownMenuTrigger>
      <DropdownMenuContent
        side={side}
        align={align}
        className="lm-new-menu font-spec lg:grid lg:grid-flow-col lg:items-start lg:gap-2"
      >
        {groups.map((group) => (
          <DropdownMenuGroup key={group.id} aria-label={group.label}>
            <DropdownMenuLabel>{group.label}</DropdownMenuLabel>
            {group.items.map((entry) => (
              <DropdownMenuItem
                key={entry.id}
                icon={<AreaTile icon={entry.icon} area={entry.area} size="sm" />}
                // The row's own icon colour must not repaint the white glyph.
                className="h-10 [&_svg]:text-on-area"
                onSelect={() => choose(entry)}
              >
                {entry.label}
              </DropdownMenuItem>
            ))}
          </DropdownMenuGroup>
        ))}
      </DropdownMenuContent>
    </DropdownMenu>
  );
}
