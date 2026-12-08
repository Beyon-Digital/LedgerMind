import React from "react";
import {
  ScrollView,
  StyleSheet,
  View,
  type ScrollViewProps,
} from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { useRouter } from "expo-router";
import {
  IconButton,
  IconChip,
  NIcon,
  NText,
  useTheme,
} from "@finops/ui-native";
import type { IconName } from "@finops/icons";

import { DESTINATIONS, navEntryFor } from "../lib/nav";

/** LM mark — accent tile + ledger bar glyph, mirroring the web LogoMark. */
export function LogoMark({ size = 22 }: { size?: number }): React.JSX.Element {
  const { colors } = useTheme();
  return (
    <View
      style={[
        styles.logoTile,
        {
          width: size,
          height: size,
          borderRadius: size * 0.32,
          backgroundColor: colors.accentDefault,
        },
      ]}
    >
      <NIcon name="book" size={size * 0.58} color={colors.textInverse} />
    </View>
  );
}

/** A page action in the header: an icon button, named for assistive
 * technology since it has no text. */
export interface HeaderAction {
  icon: IconName;
  label: string;
  onPress: () => void;
}

/** The context bar: Back on every sub screen, the screen's picture and name, and
 * the page's actions as icons. Settings and the workspace switch live in the
 * Menu tab. A screen outside the nav catalog keeps the LM mark. */
export function TopBar({
  title,
  route,
  headerAction,
  headerActions,
}: {
  title: string;
  /** The screen's own route, which names its entry in the nav catalog. */
  route?: string;
  headerAction?: HeaderAction;
  headerActions?: HeaderAction[];
}): React.JSX.Element {
  const { colors } = useTheme();
  const insets = useSafeAreaInsets();
  const router = useRouter();
  const screenIcon = route ? navEntryFor(route)?.icon : undefined;
  const tabRoot = DESTINATIONS.some((d) => d.route === route);
  const canBack = router.canGoBack();
  const actions = [
    ...(headerActions ?? []),
    ...(headerAction ? [headerAction] : []),
  ];
  return (
    <View
      style={[
        styles.topbar,
        {
          paddingTop: insets.top,
          backgroundColor: colors.surfacePrimary,
          borderBottomColor: colors.borderDefault,
        },
      ]}
    >
      {canBack || !tabRoot ? (
        <IconButton
          icon="back"
          variant="ghost"
          size={44}
          accessibilityLabel="Back"
          // A screen opened by a link has no history: Back goes Home.
          onPress={() =>
            canBack ? router.back() : router.replace("/home" as never)
          }
        />
      ) : null}
      {screenIcon ? (
        <IconChip icon={screenIcon} size="sm" />
      ) : (
        <LogoMark size={24} />
      )}
      <NText
        accessibilityRole="header"
        variant="headingSm"
        color={colors.textPrimary}
        style={{ flex: 1 }}
        numberOfLines={1}
      >
        {title}
      </NText>
      {actions.map((action) => (
        <IconButton
          key={action.label}
          icon={action.icon}
          variant="ghost"
          size={44}
          accessibilityLabel={action.label}
          onPress={action.onPress}
        />
      ))}
    </View>
  );
}

/** Shared screen scaffold: themed bg + safe topbar + padded scroll area. */
export function ScreenShell({
  title,
  route,
  children,
  scroll = true,
  scrollProps,
  headerAction,
  headerActions,
}: {
  title: string;
  route?: string;
  children: React.ReactNode;
  scroll?: boolean;
  scrollProps?: ScrollViewProps;
  headerAction?: HeaderAction;
  headerActions?: HeaderAction[];
}): React.JSX.Element {
  const { colors } = useTheme();
  const insets = useSafeAreaInsets();
  return (
    <View style={[styles.shell, { backgroundColor: colors.bgBase }]}>
      <TopBar
        title={title}
        route={route}
        headerAction={headerAction}
        headerActions={headerActions}
      />
      {scroll ? (
        <ScrollView
          style={{ flex: 1 }}
          contentContainerStyle={[
            styles.content,
            { paddingBottom: 28 + insets.bottom },
          ]}
          showsVerticalScrollIndicator={false}
          {...scrollProps}
        >
          {children}
        </ScrollView>
      ) : (
        <View
          style={[
            styles.content,
            { flex: 1, paddingBottom: 12 + insets.bottom },
          ]}
        >
          {children}
        </View>
      )}
    </View>
  );
}

const styles = StyleSheet.create({
  shell: { flex: 1 },
  topbar: {
    flexDirection: "row",
    alignItems: "center",
    gap: 8,
    minHeight: 56,
    paddingHorizontal: 8,
    paddingBottom: 6,
    borderBottomWidth: 1,
  },
  content: { paddingHorizontal: 16, paddingTop: 16, gap: 14 },
  logoTile: { alignItems: "center", justifyContent: "center" },
});
