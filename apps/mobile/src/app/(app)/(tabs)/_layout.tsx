import React, { useSyncExternalStore } from "react";
import { useRouter } from "expo-router";
import { NativeTabs } from "expo-router/unstable-native-tabs";
import { useTheme } from "@finops/ui-native";

import { NoWorkspace } from "../../../components/no-workspace";
import { useInboxState } from "../../../lib/inbox-hooks";
import { activeWorkspace, onWorkspaceChange } from "../../../lib/workspace";
import { countLabel, inboxTabName } from "../../../screens/tasks/unseen";

/* Our own glyphs, rendered by `scripts/generate-tab-icons.mjs`. */
const TAB_ICONS = {
  home: {
    default: require("../../../../assets/tab-icons/home.png"),
    selected: require("../../../../assets/tab-icons/home-selected.png"),
  },
  inbox: {
    default: require("../../../../assets/tab-icons/inbox.png"),
    selected: require("../../../../assets/tab-icons/inbox-selected.png"),
  },
  new: {
    default: require("../../../../assets/tab-icons/new.png"),
    selected: require("../../../../assets/tab-icons/new-selected.png"),
  },
  ask: {
    default: require("../../../../assets/tab-icons/ask.png"),
    selected: require("../../../../assets/tab-icons/ask-selected.png"),
  },
  menu: {
    default: require("../../../../assets/tab-icons/menu.png"),
    selected: require("../../../../assets/tab-icons/menu-selected.png"),
  },
};

/** The bottom bar — Home · Inbox · Add · Copilot · More, the platform-native tab
 * bar (UITabBarController on iOS, Material bottom navigation on Android) so
 * system insets, touch feedback, badges and accessibility come free. Every tab
 * shows its name: by owner direction, 28 December 2026, which reverses the
 * icons-only bar of 8 December, because five unnamed icons told nobody where to
 * go. Nothing is drawn behind the open one: its icon fills and it takes the
 * accent, the rest are quiet. Inbox carries the number of Needs-you items that
 * arrived since the person last looked, as a native badge with the count in its
 * accessible name. "Add" is never selected: the native bar holds the current tab
 * (`disabled`) and the press opens the Add sheet. */
function Tabs(): React.JSX.Element {
  const { colors } = useTheme();
  const unseen = useInboxState().data?.unseen_count ?? 0;
  const router = useRouter();
  return (
    <NativeTabs
      tintColor={colors.accentDefault}
      iconColor={{
        default: colors.textTertiary,
        selected: colors.accentDefault,
      }}
      backgroundColor={colors.surfacePrimary}
      shadowColor={colors.borderDefault}
      disableIndicator
      // The names are read, so they are a step darker than the icons.
      labelStyle={{
        default: { color: colors.textSecondary },
        selected: { color: colors.accentStrong },
      }}
      labelVisibilityMode="labeled"
      // The bar stays put: shrunk to one button it hid "Add" and covered rows.
      minimizeBehavior="never"
    >
      <NativeTabs.Trigger name="home" accessibilityLabel="Home">
        <NativeTabs.Trigger.Icon src={TAB_ICONS.home} />
        <NativeTabs.Trigger.Label>Home</NativeTabs.Trigger.Label>
      </NativeTabs.Trigger>
      <NativeTabs.Trigger
        name="tasks"
        accessibilityLabel={inboxTabName(unseen)}
      >
        <NativeTabs.Trigger.Icon src={TAB_ICONS.inbox} />
        <NativeTabs.Trigger.Label>Inbox</NativeTabs.Trigger.Label>
        {/* A badge with a value shows even when `hidden`, so give it none. */}
        <NativeTabs.Trigger.Badge hidden={unseen === 0}>
          {unseen > 0 ? countLabel(unseen) : undefined}
        </NativeTabs.Trigger.Badge>
      </NativeTabs.Trigger>
      <NativeTabs.Trigger
        name="new"
        accessibilityLabel="Add"
        disabled
        listeners={{ tabPress: () => router.push("/create" as never) }}
      >
        <NativeTabs.Trigger.Icon src={TAB_ICONS.new} />
        <NativeTabs.Trigger.Label>Add</NativeTabs.Trigger.Label>
      </NativeTabs.Trigger>
      <NativeTabs.Trigger name="ask" accessibilityLabel="Copilot">
        <NativeTabs.Trigger.Icon src={TAB_ICONS.ask} />
        <NativeTabs.Trigger.Label>Copilot</NativeTabs.Trigger.Label>
      </NativeTabs.Trigger>
      <NativeTabs.Trigger name="menu" accessibilityLabel="More">
        <NativeTabs.Trigger.Icon src={TAB_ICONS.menu} />
        <NativeTabs.Trigger.Label>More</NativeTabs.Trigger.Label>
      </NativeTabs.Trigger>
    </NativeTabs>
  );
}

/** Every tab shows a workspace. Someone with none yet makes or joins one here,
 * and the pages that open over the tabs (Join, a firm's clients) still do. */
export default function TabsLayout(): React.JSX.Element {
  const workspace = useSyncExternalStore(
    onWorkspaceChange,
    activeWorkspace,
    activeWorkspace,
  );
  return workspace === null ? <NoWorkspace /> : <Tabs />;
}
