import React from "react";
import { ScrollView, StyleSheet, View, type ScrollViewProps } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { useNavigation } from "expo-router";
import {
  Avatar,
  IconButton,
  NIcon,
  NText,
  useTheme,
} from "@finops/ui-native";

import { readAccessToken } from "../lib/auth";

/** LM mark — violet tile + ledger bar glyph, mirroring the web LogoMark. */
export function LogoMark({ size = 22 }: { size?: number }): React.JSX.Element {
  const { colors } = useTheme();
  return (
    <View
      style={[
        styles.logoTile,
        { width: size, height: size, borderRadius: size * 0.32, backgroundColor: colors.accentDefault },
      ]}
    >
      <NIcon name="book" size={size * 0.58} color={colors.textInverse} />
    </View>
  );
}

/** Figma mobile topbar — hamburger + LM mark + page name + avatar. */
export function TopBar({
  title,
  onAvatarPress,
}: {
  title: string;
  onAvatarPress?: () => void;
}): React.JSX.Element {
  const { colors } = useTheme();
  const insets = useSafeAreaInsets();
  const navigation = useNavigation();
  const openDrawer = () => {
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    (navigation as any).openDrawer?.();
  };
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
      <IconButton icon="menu" variant="ghost" accessibilityLabel="Open navigation" onPress={openDrawer} />
      <LogoMark size={24} />
      <NText variant="headingSm" color={colors.textPrimary} style={{ flex: 1 }} numberOfLines={1}>
        {title}
      </NText>
      <Avatar initials={readAccessToken() ? "LM" : "?"} size={30} />
      {onAvatarPress ? <View style={styles.avatarHit} /> : null}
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
}: {
  title: string;
  children: React.ReactNode;
  scroll?: boolean;
  scrollProps?: ScrollViewProps;
  onAvatarPress?: () => void;
}): React.JSX.Element {
  const { colors } = useTheme();
  const insets = useSafeAreaInsets();
  return (
    <View style={[styles.shell, { backgroundColor: colors.bgBase }]}>
      <TopBar title={title} onAvatarPress={onAvatarPress} />
      {scroll ? (
        <ScrollView
          style={{ flex: 1 }}
          contentContainerStyle={[styles.content, { paddingBottom: 28 + insets.bottom }]}
          showsVerticalScrollIndicator={false}
          {...scrollProps}
        >
          {children}
        </ScrollView>
      ) : (
        <View style={[styles.content, { flex: 1, paddingBottom: 12 + insets.bottom }]}>{children}</View>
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
