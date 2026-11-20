import React from "react";
import {
  ScrollView,
  StyleSheet,
  View,
  type ScrollViewProps,
} from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { useRouter } from "expo-router";
import { Avatar, IconButton, NIcon, NText, useTheme } from "@finops/ui-native";
import type { IconName } from "@finops/icons";

import { readAccessToken } from "../lib/auth";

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

/** One extra action in the context bar, for a screen that has a settings page
 * of its own (the Ask tab's AI settings). */
export interface HeaderAction {
  icon: IconName;
  /** What assistive technology says; the icon has no text. */
  label: string;
  onPress: () => void;
}

/** v2 mobile context bar — More-menu + LM mark + page name + avatar.
 * The four destinations live in the bottom tab bar; this bar carries the
 * secondary navigation entry (tools, workspace, settings). */
export function TopBar({
  title,
  onAvatarPress,
  headerAction,
}: {
  title: string;
  onAvatarPress?: () => void;
  headerAction?: HeaderAction;
}): React.JSX.Element {
  const { colors } = useTheme();
  const insets = useSafeAreaInsets();
  const router = useRouter();
  const canBack = router.canGoBack();
  const openMore = () => router.push("/more" as never);
  const openSettings = () => router.push("/settings" as never);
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
      {canBack ? (
        <IconButton
          icon="back"
          variant="ghost"
          accessibilityLabel="Back"
          onPress={() => router.back()}
        />
      ) : (
        <IconButton
          icon="menu"
          variant="ghost"
          accessibilityLabel="Open more"
          onPress={openMore}
        />
      )}
      <LogoMark size={24} />
      <NText
        variant="headingSm"
        color={colors.textPrimary}
        style={{ flex: 1 }}
        numberOfLines={1}
      >
        {title}
      </NText>
      {headerAction ? (
        <IconButton
          icon={headerAction.icon}
          variant="ghost"
          accessibilityLabel={headerAction.label}
          onPress={headerAction.onPress}
        />
      ) : null}
      <IconButton
        icon="settings"
        variant="ghost"
        accessibilityLabel="Settings"
        onPress={onAvatarPress ?? openSettings}
      />
      <Avatar initials={readAccessToken() ? "LM" : "?"} size={30} />
    </View>
  );
}

/** Shared screen scaffold: themed bg + safe topbar + padded scroll area. */
export function ScreenShell({
  title,
  children,
  scroll = true,
  scrollProps,
  onAvatarPress,
  headerAction,
}: {
  title: string;
  children: React.ReactNode;
  scroll?: boolean;
  scrollProps?: ScrollViewProps;
  onAvatarPress?: () => void;
  headerAction?: HeaderAction;
}): React.JSX.Element {
  const { colors } = useTheme();
  const insets = useSafeAreaInsets();
  return (
    <View style={[styles.shell, { backgroundColor: colors.bgBase }]}>
      <TopBar
        title={title}
        onAvatarPress={onAvatarPress}
        headerAction={headerAction}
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
    gap: 10,
    paddingHorizontal: 10,
    paddingBottom: 10,
    borderBottomWidth: 1,
  },
  avatarHit: { position: "absolute", right: 0, top: 0, bottom: 0, width: 56 },
  content: { paddingHorizontal: 16, paddingTop: 16, gap: 14 },
  logoTile: { alignItems: "center", justifyContent: "center" },
});
