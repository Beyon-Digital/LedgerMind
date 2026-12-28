//! One way to go: the area's own coloured icon, a name, and one short line that
//! says what is there. The rows of More, of its sections and of Add.

import React from "react";
import { StyleSheet, View } from "react-native";
import type { AreaName } from "@finops/design-tokens";
import type { IconName } from "@finops/icons";
import {
  AreaTile,
  LedgerIcon,
  NText,
  PressableScale,
  haptic,
  useTheme,
} from "@finops/ui-native";

export function PlaceRow({
  icon,
  area,
  name,
  about,
  end,
  more,
  onPress,
  testID,
}: {
  icon: IconName;
  area: AreaName;
  name: string;
  about?: string;
  /** A short count before the arrow. */
  end?: string;
  /** Set on a row that opens in place rather than going somewhere. */
  more?: { open: boolean };
  onPress: () => void;
  testID?: string;
}): React.JSX.Element {
  const { colors } = useTheme();
  return (
    <PressableScale
      scale="row"
      testID={testID}
      accessibilityRole="button"
      accessibilityLabel={name}
      // The name stays short to hear; the line follows it.
      accessibilityHint={about}
      accessibilityState={more ? { expanded: more.open } : undefined}
      onPress={() => {
        haptic.selection();
        onPress();
      }}
      style={styles.row}
    >
      <AreaTile name={icon} area={area} size={44} />
      <View style={styles.words}>
        <NText variant="strong" color={colors.textPrimary}>
          {name}
        </NText>
        {about ? (
          <NText variant="small" color={colors.textSecondary} numberOfLines={2}>
            {about}
          </NText>
        ) : null}
      </View>
      {end ? (
        <NText variant="strong" color={colors.textSecondary}>
          {end}
        </NText>
      ) : null}
      <View style={more?.open ? styles.turned : null}>
        <LedgerIcon
          name={more ? "chevron-down" : "chevron"}
          size={20}
          color={colors.textTertiary}
        />
      </View>
    </PressableScale>
  );
}

const styles = StyleSheet.create({
  row: {
    flexDirection: "row",
    alignItems: "center",
    gap: 14,
    minHeight: 60,
    paddingVertical: 8,
  },
  words: { flex: 1, minWidth: 0, gap: 2 },
  turned: { transform: [{ rotate: "180deg" }] },
});
