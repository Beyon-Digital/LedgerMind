//! "+ New": the web's groups, with the person's three most used first, as a
//! native sheet of native rows. A row the role may not use is not offered. Used
//! by the "+" tab's sheet and by the `/new` screen behind a direct link.

import React, { useEffect, useState } from "react";
import { useRouter } from "expo-router";
import {
  NativeForm,
  NativeRow,
  NativeSection,
  NativeSheet,
  haptic,
} from "@finops/ui-native";

import { NEW_GROUPS, type NewItem } from "../lib/nav";
import {
  countNewUse,
  frequentNew,
  readNewUsage,
  type NewUsage,
} from "../lib/new-usage";
import { useDeniedOperations } from "../lib/settings";
import { useActiveTenant } from "../lib/ui-hooks";

/** Native content: place it inside a `NativeHost` or a `NativeSheet`. */
export function NewMenu({
  onChoose,
}: {
  /** Closes whatever holds the menu before the screen opens. */
  onChoose?: () => void;
}): React.JSX.Element {
  const router = useRouter();
  const tenant = useActiveTenant();
  const denied = useDeniedOperations();
  const [usage, setUsage] = useState<NewUsage>({});

  // Read when the menu opens, so no row moves under the finger.
  useEffect(() => {
    let live = true;
    void readNewUsage(tenant).then((read) => {
      if (live) setUsage(read);
    });
    return () => {
      live = false;
    };
  }, [tenant]);

  const open = (entry: NewItem) => {
    haptic.selection();
    void countNewUse(tenant, entry.id);
    onChoose?.();
    router.push(entry.route as never);
  };

  const groups = NEW_GROUPS.map((group) => ({
    ...group,
    items: group.items.filter((entry) => !denied.data?.has(entry.operation)),
  }));
  const frequent = frequentNew(
    usage,
    groups.flatMap((group) => group.items),
  );

  return (
    <NativeForm>
      {[{ id: "frequent", label: "Frequent", items: frequent }, ...groups]
        .filter((group) => group.items.length > 0)
        .map((group) => (
          <NativeSection key={group.id} title={group.label}>
            {group.items.map((entry) => (
              <NativeRow
                key={entry.id}
                title={entry.label}
                testID={`${group.id}-${entry.id}`}
                onPress={() => open(entry)}
              />
            ))}
          </NativeSection>
        ))}
    </NativeForm>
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
    <NativeSheet open={open} onClose={onClose}>
      {open ? <NewMenu onChoose={onClose} /> : null}
    </NativeSheet>
  );
}
