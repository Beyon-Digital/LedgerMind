//! "+ New": the web's groups, with the person's three most used first, as rows
//! with an icon in the area's colour beside the name. A row the role may not
//! use is not offered.

import React, { useEffect, useState } from "react";
import { StyleSheet, View } from "react-native";
import { useRouter } from "expo-router";
import {
  AreaTile,
  Card,
  NText,
  PressableScale,
  haptic,
  useTheme,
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

export function NewMenu({
  onChoose,
}: {
  /** Closes whatever holds the menu before the screen opens. */
  onChoose?: () => void;
}): React.JSX.Element {
  const { colors } = useTheme();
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
    <View style={styles.groups}>
      {[{ id: "frequent", label: "Frequent", items: frequent }, ...groups]
        .filter((group) => group.items.length > 0)
        .map((group) => (
          <Card key={group.id}>
            <NText
              variant="heading"
              color={colors.textPrimary}
              accessibilityRole="header"
              style={styles.heading}
            >
              {group.label}
            </NText>
            {group.items.map((entry) => (
              <PressableScale
                key={entry.id}
                testID={`${group.id}-${entry.id}`}
                accessibilityRole="button"
                accessibilityLabel={entry.label}
                onPress={() => open(entry)}
                style={styles.row}
              >
                <AreaTile name={entry.icon} area={entry.area} size={44} />
                <NText
                  variant="body"
                  color={colors.textPrimary}
                  style={styles.label}
                >
                  {entry.label}
                </NText>
              </PressableScale>
            ))}
          </Card>
        ))}
    </View>
  );
}

const styles = StyleSheet.create({
  groups: { gap: 14 },
  heading: { marginBottom: 6 },
  row: {
    flexDirection: "row",
    alignItems: "center",
    gap: 14,
    minHeight: 56,
    paddingVertical: 6,
  },
  label: { flex: 1, fontWeight: "600" },
});
