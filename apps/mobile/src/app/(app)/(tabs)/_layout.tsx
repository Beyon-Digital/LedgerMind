import React, { useState } from "react";
import { NativeTabs } from "expo-router/unstable-native-tabs";
import { useTheme } from "@finops/ui-native";

import { NewSheet } from "../../../components/new-menu";
import { useInboxState } from "../../../lib/inbox-hooks";
import { countLabel, inboxTabName } from "../../../screens/tasks/unseen";

/** The bottom bar — Home · Inbox · + · Copilot · Menu, the platform-native tab
 * bar (UITabBarController on iOS, Material bottom navigation on Android) so
 * system insets, touch feedback, badges and accessibility come free. Tabs are
 * large icons with no visible label (each keeps its name for screen readers) and
 * nothing is drawn behind the open one: its icon fills and takes the accent,
 * the rest are the quiet `text-3`. Inbox carries the number of Needs-you items that arrived since the
 * person last looked, as a native badge with the count in its accessible name.
 * "+" is never selected: the native bar holds the current tab (`disabled`) and
 * the press opens the "+ New" sheet. */
export default function TabsLayout(): React.JSX.Element {
  const { colors } = useTheme();
  const unseen = useInboxState().data?.unseen_count ?? 0;
  const [creating, setCreating] = useState(false);
  return (
    <>
      <NativeTabs
        tintColor={colors.accentDefault}
        iconColor={{
          default: colors.textTertiary,
          selected: colors.accentDefault,
        }}
        backgroundColor={colors.surfacePrimary}
        shadowColor={colors.borderDefault}
        disableIndicator
        labelVisibilityMode="unlabeled"
        minimizeBehavior="onScrollDown"
      >
        <NativeTabs.Trigger name="home" accessibilityLabel="Home">
          <NativeTabs.Trigger.Icon
            src={{
              default: require("../../../../assets/tab-icons/home.png"),
              selected: require("../../../../assets/tab-icons/home-selected.png"),
            }}
          />
          <NativeTabs.Trigger.Label hidden>Home</NativeTabs.Trigger.Label>
        </NativeTabs.Trigger>
        <NativeTabs.Trigger
          name="tasks"
          accessibilityLabel={inboxTabName(unseen)}
        >
          <NativeTabs.Trigger.Icon
            src={{
              default: require("../../../../assets/tab-icons/inbox.png"),
              selected: require("../../../../assets/tab-icons/inbox-selected.png"),
            }}
          />
          <NativeTabs.Trigger.Label hidden>Inbox</NativeTabs.Trigger.Label>
          <NativeTabs.Trigger.Badge hidden={unseen === 0}>
            {countLabel(unseen)}
          </NativeTabs.Trigger.Badge>
        </NativeTabs.Trigger>
        <NativeTabs.Trigger
          name="new"
          accessibilityLabel="New"
          disabled
          listeners={{ tabPress: () => setCreating(true) }}
        >
          <NativeTabs.Trigger.Icon
            src={require("../../../../assets/tab-icons/new.png")}
          />
          <NativeTabs.Trigger.Label hidden>New</NativeTabs.Trigger.Label>
        </NativeTabs.Trigger>
        <NativeTabs.Trigger name="ask" accessibilityLabel="Copilot">
          <NativeTabs.Trigger.Icon
            src={{
              default: require("../../../../assets/tab-icons/ask.png"),
              selected: require("../../../../assets/tab-icons/ask-selected.png"),
            }}
          />
          <NativeTabs.Trigger.Label hidden>Copilot</NativeTabs.Trigger.Label>
        </NativeTabs.Trigger>
        <NativeTabs.Trigger name="menu" accessibilityLabel="Menu">
          <NativeTabs.Trigger.Icon
            src={{
              default: require("../../../../assets/tab-icons/menu.png"),
              selected: require("../../../../assets/tab-icons/menu-selected.png"),
            }}
          />
          <NativeTabs.Trigger.Label hidden>Menu</NativeTabs.Trigger.Label>
        </NativeTabs.Trigger>
      </NativeTabs>
      <NewSheet open={creating} onClose={() => setCreating(false)} />
    </>
  );
}
