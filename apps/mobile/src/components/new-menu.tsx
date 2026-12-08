//! "+ New": the web's groups, with the person's three most used first, each a
//! large icon in its area's colour. A row the role may not use is not offered.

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

  // Read when the menu opens, so no tile moves under the finger.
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
            <View style={styles.grid}>
              {group.items.map((entry) => (
                <View key={entry.id} style={styles.cell}>
                  <PressableScale
                    testID={`${group.id}-${entry.id}`}
                    accessibilityRole="button"
                    accessibilityLabel={entry.label}
                    onPress={() => open(entry)}
                    style={styles.tile}
                  >
                    <AreaTile name={entry.icon} area={entry.area} />
                    <NText
                      variant="caption"
                      color={colors.textPrimary}
                      numberOfLines={2}
                      style={styles.label}
                    >
                      {entry.label}
                    </NText>
                  </PressableScale>
                </View>
              ))}
            </View>
          </Card>
        ))}
    </View>
  );
}

const styles = StyleSheet.create({
  groups: { gap: 14 },
  heading: { marginBottom: 12 },
  grid: { flexDirection: "row", flexWrap: "wrap", rowGap: 16 },
  cell: { width: "25%", alignItems: "center" },
  tile: { alignItems: "center", gap: 8, paddingHorizontal: 2 },
  label: { textAlign: "center", fontWeight: "600" },
});
