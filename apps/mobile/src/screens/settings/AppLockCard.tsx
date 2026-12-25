//! App lock in Settings: one switch, named for the check this device has. It is
//! about this phone, not the workspace, so it sits beside Appearance.

import React, { useEffect, useState } from "react";
import { Pressable, StyleSheet, View } from "react-native";
import {
  CardShell,
  NSwitch,
  NText,
  Skeleton,
  useTheme,
} from "@finops/ui-native";

import { deviceCheck, setAppLock, useAppLock } from "../../lib/app-lock";

export function AppLockCard(): React.JSX.Element {
  const { colors } = useTheme();
  const { enabled } = useAppLock();
  // Undefined until the device has answered; null when nothing is enrolled.
  const [check, setCheck] = useState<string | null | undefined>(undefined);

  useEffect(() => {
    let live = true;
    void deviceCheck().then((found) => {
      if (live) setCheck(found);
    });
    return () => {
      live = false;
    };
  }, []);

  const label = `Require ${check ?? "passcode"}`;
  const toggle = () => void setAppLock(!enabled);

  return (
    <CardShell icon="shield" title="App lock">
      {check === undefined ? (
        <Skeleton height={44} radius={12} />
      ) : check === null && !enabled ? (
        <NText variant="body" color={colors.textSecondary}>
          Not available on this device
        </NText>
      ) : (
        // The whole row is the switch, so its words name it.
        <Pressable
          accessibilityRole="switch"
          accessibilityLabel={label}
          accessibilityState={{ checked: enabled }}
          onPress={toggle}
          style={styles.row}
        >
          <NText variant="body" color={colors.textPrimary} style={styles.grow}>
            {label}
          </NText>
          <View
            pointerEvents="none"
            accessibilityElementsHidden
            importantForAccessibility="no-hide-descendants"
          >
            <NSwitch value={enabled} onValueChange={toggle} />
          </View>
        </Pressable>
      )}
    </CardShell>
  );
}

const styles = StyleSheet.create({
  row: { flexDirection: "row", alignItems: "center", gap: 12, minHeight: 44 },
  grow: { flex: 1, minWidth: 0 },
});
