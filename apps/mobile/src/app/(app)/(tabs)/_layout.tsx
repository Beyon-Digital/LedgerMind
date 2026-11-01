import React from "react";
import { NativeTabs } from "expo-router/unstable-native-tabs";
import { useTheme } from "@finops/ui-native";

/** v2 bottom navigation — platform-native tab bar (UITabBarController on
 * iOS, Material bottom navigation on Android) so system insets, touch
 * feedback, badges and accessibility come free. The four v2 destinations
 * match the web shell; expert surfaces stay behind the More screen. */
export default function TabsLayout(): React.JSX.Element {
  const { colors } = useTheme();
  return (
    <NativeTabs
      tintColor={colors.accentStrong}
      iconColor={{
        default: colors.textTertiary,
        selected: colors.accentStrong,
      }}
      labelStyle={{
        default: { color: colors.textTertiary },
        selected: { color: colors.accentStrong },
      }}
      backgroundColor={colors.surfacePrimary}
      shadowColor={colors.borderDefault}
      indicatorColor={colors.accentSubtle}
      minimizeBehavior="onScrollDown"
    >
      <NativeTabs.Trigger name="home">
        <NativeTabs.Trigger.Icon
          src={require("../../../../assets/tab-icons/home.png")}
        />
        <NativeTabs.Trigger.Label>Home</NativeTabs.Trigger.Label>
      </NativeTabs.Trigger>
      <NativeTabs.Trigger name="tasks">
        <NativeTabs.Trigger.Icon
          src={require("../../../../assets/tab-icons/tasks.png")}
        />
        <NativeTabs.Trigger.Label>Tasks</NativeTabs.Trigger.Label>
      </NativeTabs.Trigger>
      <NativeTabs.Trigger name="money">
        <NativeTabs.Trigger.Icon
          src={require("../../../../assets/tab-icons/money.png")}
        />
        <NativeTabs.Trigger.Label>Money</NativeTabs.Trigger.Label>
      </NativeTabs.Trigger>
      <NativeTabs.Trigger name="ask">
        <NativeTabs.Trigger.Icon
          src={require("../../../../assets/tab-icons/ask.png")}
        />
        <NativeTabs.Trigger.Label>Ask</NativeTabs.Trigger.Label>
      </NativeTabs.Trigger>
    </NativeTabs>
  );
}
