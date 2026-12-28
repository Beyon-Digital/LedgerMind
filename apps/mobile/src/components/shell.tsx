import React from "react";
import {
  Platform,
  Pressable,
  ScrollView,
  StyleSheet,
  View,
  type ScrollViewProps,
} from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { Stack, useRouter } from "expo-router";
import {
  NIcon,
  NText,
  Symbol,
  useTheme,
  useWideLayout,
} from "@finops/ui-native";
import type { IconName, LedgerGlyphName } from "@finops/icons";

import { DESTINATIONS } from "../lib/nav";
import { KeyboardLift } from "./keyboard";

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
  /** A shared icon, or one only our own set draws (flame, history). */
  icon: IconName | LedgerGlyphName;
  label: string;
  onPress: () => void;
  /** A short count beside the icon, e.g. the streak. */
  count?: string;
}

/** One header action: a platform symbol in a 44pt target, named for assistive
 * technology since it has no text. */
export function HeaderButton({
  icon,
  label,
  onPress,
  count,
  color,
}: HeaderAction & { color?: string }): React.JSX.Element {
  const { colors } = useTheme();
  return (
    <Pressable
      accessibilityRole="button"
      accessibilityLabel={label}
      onPress={onPress}
      style={({ pressed }) => [
        styles.headerButton,
        pressed && { opacity: 0.6 },
      ]}
    >
      <Symbol
        name={icon as IconName}
        size={22}
        color={color ?? colors.accentDefault}
      />
      {count ? (
        <NText variant="strong" color={colors.textPrimary}>
          {count}
        </NText>
      ) : null}
    </Pressable>
  );
}

/** Shared screen scaffold. The header is the platform's own (ADR-0015): a large
 * title on iOS tab roots, the system back button and gesture, and the page's
 * actions as symbols. */
export function ScreenShell({
  title,
  route,
  children,
  scroll = true,
  bleed = false,
  scrollProps,
  headerAction,
  headerActions,
  measure = "page",
  onBack,
  bottomInset = 0,
}: {
  title: string;
  /** The screen's own route, which says whether it is a tab root. */
  route?: string;
  children: React.ReactNode;
  scroll?: boolean;
  /** A native list screen: it runs edge to edge and scrolls itself, so pass
   * `scroll={false}` and pad anything above the list yourself. */
  bleed?: boolean;
  scrollProps?: ScrollViewProps;
  headerAction?: HeaderAction;
  headerActions?: HeaderAction[];
  /** How wide the page gets on a tablet: a form or a record stays at a reading
   * width, a list of records has room for its columns. */
  measure?: "page" | "list";
  /** What Back does here, instead of leaving the page (a step back in a
   * wizard). The swipe that would leave it is off meanwhile. */
  onBack?: () => void;
  /** Safe-area padding a `bleed` page's own footer has: the keyboard covers
   * it, so the footer sits right on the keyboard. */
  bottomInset?: number;
}): React.JSX.Element {
  const { colors } = useTheme();
  const wide = useWideLayout();
  const insets = useSafeAreaInsets();
  const router = useRouter();
  const tabRoot = DESTINATIONS.some((d) => d.route === route);
  const actions = [
    ...(headerActions ?? []),
    ...(headerAction ? [headerAction] : []),
  ];
  const largeTitle = tabRoot && Platform.OS === "ios";
  // Under a large title the scroll view runs behind a clear header; an opaque
  // one there leaves the title blank until the page is scrolled.
  const clearHeader = largeTitle && scroll;
  // A screen opened by a link has no history: Back goes Home.
  const stranded = !tabRoot && !router.canGoBack?.();
  const header = (
    <Stack.Screen
      options={{
        headerShown: true,
        title,
        headerLargeTitle: largeTitle,
        headerTransparent: clearHeader,
        headerBackButtonDisplayMode: "minimal",
        headerShadowVisible: false,
        headerTintColor: colors.accentDefault,
        headerStyle: clearHeader
          ? undefined
          : { backgroundColor: colors.bgBase },
        headerTitleStyle: { color: colors.textPrimary },
        headerLargeTitleStyle: { color: colors.textPrimary },
        // Left out otherwise: a page over a sheet has a Back from its layout.
        ...(onBack && { gestureEnabled: false }),
        ...((onBack || stranded) && {
          headerLeft: () => (
            <HeaderButton
              icon="back"
              label="Back"
              color={colors.textPrimary}
              onPress={onBack ?? (() => router.replace("/home" as never))}
            />
          ),
        }),
        headerRight: actions.length
          ? () => (
              <View style={styles.headerActions}>
                {actions.map((action) => (
                  <HeaderButton key={action.label} {...action} />
                ))}
              </View>
            )
          : undefined,
      }}
    />
  );
  // The scroll view is the screen's root, so iOS can collapse the large title.
  if (scroll) {
    const page = (
      <ScrollView
        style={[styles.shell, { backgroundColor: colors.bgBase }]}
        contentInsetAdjustmentBehavior="automatic"
        contentContainerStyle={[
          styles.content,
          wide && [
            styles.centred,
            {
              maxWidth:
                tabRoot || measure === "list" ? LIST_MEASURE : PAGE_MEASURE,
            },
          ],
          { paddingBottom: 28 + insets.bottom },
        ]}
        showsVerticalScrollIndicator={false}
        // iOS insets for the keyboard and brings the focused field into view.
        automaticallyAdjustKeyboardInsets
        keyboardShouldPersistTaps="handled"
        keyboardDismissMode={Platform.OS === "ios" ? "interactive" : "on-drag"}
        {...scrollProps}
      >
        {children}
      </ScrollView>
    );
    return (
      <>
        {header}
        {Platform.OS === "android" ? <KeyboardLift>{page}</KeyboardLift> : page}
      </>
    );
  }
  return (
    <View style={[styles.shell, { backgroundColor: colors.bgBase }]}>
      {header}
      <KeyboardLift inset={bleed ? bottomInset : insets.bottom}>
        <View
          style={[
            bleed
              ? styles.bleed
              : [
                  styles.content,
                  { flex: 1, paddingBottom: 12 + insets.bottom },
                ],
            // A list and the search above it share the same two edges.
            wide && [
              styles.centred,
              {
                maxWidth:
                  bleed || tabRoot || measure === "list"
                    ? LIST_MEASURE
                    : PAGE_MEASURE,
              },
            ],
          ]}
        >
          {children}
        </View>
      </KeyboardLift>
    </View>
  );
}

const PAGE_MEASURE = 760;
const LIST_MEASURE = 1100;

const styles = StyleSheet.create({
  shell: { flex: 1 },
  centred: { width: "100%", alignSelf: "center" },
  headerActions: { flexDirection: "row", gap: 4 },
  headerButton: {
    flexDirection: "row",
    gap: 4,
    paddingHorizontal: 4,
    minWidth: 44,
    minHeight: 44,
    alignItems: "center",
    justifyContent: "center",
  },
  content: { paddingHorizontal: 16, paddingTop: 16, gap: 14 },
  bleed: { flex: 1, paddingTop: 12, gap: 4 },
  logoTile: { alignItems: "center", justifyContent: "center" },
});
