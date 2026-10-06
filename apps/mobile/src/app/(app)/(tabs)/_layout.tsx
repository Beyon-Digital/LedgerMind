import React from "react";
import { StyleSheet, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { Tabs, usePathname, useRouter } from "expo-router";
import { NavItem, useTheme } from "@finops/ui-native";

import { DESTINATIONS, activeDestination } from "../../../lib/nav";

/** Custom bottom tab bar — 4 v2 destinations, safe-area padded, tab
 * layout from the shared molecule (64px target, icon + overline label). */
function BottomTabs(): React.JSX.Element {
  const { colors } = useTheme();
  const pathname = usePathname();
  const router = useRouter();
  const insets = useSafeAreaInsets();
  const active = activeDestination(pathname);
  return (
    <View
      style={[
        styles.bar,
        {
          backgroundColor: colors.surfacePrimary,
          borderTopColor: colors.borderDefault,
          paddingBottom: insets.bottom,
        },
      ]}
    >
      {DESTINATIONS.map((item) => (
        <NavItem
          key={item.id}
          item={item}
          layout="tab"
          active={active === item.id}
          onPress={() => router.push(item.route as never)}
        />
      ))}
    </View>
  );
}

export default function TabsLayout(): React.JSX.Element {
  return (
    <Tabs screenOptions={{ headerShown: false }} tabBar={() => <BottomTabs />}>
      <Tabs.Screen name="home" />
      <Tabs.Screen name="tasks" />
      <Tabs.Screen name="money" />
      <Tabs.Screen name="ask" />
    </Tabs>
  );
}

const styles = StyleSheet.create({
  bar: {
    flexDirection: "row",
    alignItems: "stretch",
    justifyContent: "space-around",
    minHeight: 64,
    borderTopWidth: 1,
  },
});
