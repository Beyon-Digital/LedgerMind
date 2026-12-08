//! "+ New": the same groups as the web, as labelled tiles. Used by the sheet the
//! "+" tab opens and by the `/new` screen behind a direct link.

import React, { useEffect, useState } from "react";
import { View } from "react-native";
import { useRouter } from "expo-router";
import { NavSection, NavTile, TileGrid } from "@finops/ui-native";

import { NEW_GROUPS, type MobileNavItem } from "../lib/nav";
import { countNewUse, frequentNew, readNewUsage } from "../lib/new-usage";
import { useActiveTenant } from "../lib/ui-hooks";
import { Sheet } from "./sheet";

export function NewMenu({
  onChoose,
}: {
  /** Closes whatever holds the menu before the screen opens. */
  onChoose?: () => void;
}): React.JSX.Element {
  const router = useRouter();
  const tenant = useActiveTenant();
  const [frequent, setFrequent] = useState<MobileNavItem[]>([]);

  useEffect(() => {
    let live = true;
    void readNewUsage(tenant).then((usage) => {
      if (live) setFrequent(frequentNew(usage));
    });
    return () => {
      live = false;
    };
  }, [tenant]);

  const open = (entry: MobileNavItem) => {
    void countNewUse(tenant, entry.id);
    onChoose?.();
    router.push(entry.route as never);
  };

  const groups = frequent.length
    ? [{ id: "frequent", label: "Frequent", items: frequent }, ...NEW_GROUPS]
    : NEW_GROUPS;

  return (
    <View style={{ gap: 14 }}>
      {groups.map((group) => (
        <NavSection key={group.id} label={group.label}>
          <TileGrid>
            {group.items.map((entry) => (
              <NavTile
                key={entry.id}
                icon={entry.icon}
                label={entry.label}
                onPress={() => open(entry)}
              />
            ))}
          </TileGrid>
        </NavSection>
      ))}
    </View>
  );
}

export function NewSheet({
  open,
  onClose,
}: {
  open: boolean;
  onClose: () => void;
}): React.JSX.Element {
  return (
    <Sheet open={open} title="New" onClose={onClose}>
      {open ? <NewMenu onChoose={onClose} /> : null}
    </Sheet>
  );
}
