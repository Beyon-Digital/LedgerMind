//! Menu: the workspace at the top, a search for any page, then every page in the
//! web's sections, each area in its own colour (ADR-0017) with our own icons.

import React, { useState } from "react";
import { StyleSheet, View } from "react-native";
import { useRouter } from "expo-router";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import Animated, { FadeInDown } from "react-native-reanimated";
import { financeV2Api } from "@finops/api-client";
import { motion, type AreaName, radius } from "@finops/design-tokens";
import {
  AreaFill,
  AreaTile,
  Button,
  Card,
  LedgerIcon,
  NText,
  PressableScale,
  TextField,
  haptic,
  useTheme,
} from "@finops/ui-native";

import { ScreenShell } from "../../components/shell";
import { signOut } from "../../lib/auth";
import { MENU_SECTIONS, sectionLabel, type MobileNavItem } from "../../lib/nav";
import { workspaceKeys } from "../../lib/query";
import { isForbidden, useInboundEmail } from "../../lib/settings";
import { useTaxName } from "../../lib/standard-hooks";
import { useActiveTenant } from "../../lib/ui-hooks";
import { clearWorkspace } from "../../lib/workspace";

function WorkspaceCard(): React.JSX.Element {
  const router = useRouter();
  const tenant = useActiveTenant();
  const entity = useQuery({
    queryKey: [...workspaceKeys.books(tenant), "entity"],
    queryFn: () => financeV2Api.entity(),
  });
  const name = entity.data?.display_name ?? "Your workspace";
  return (
    <PressableScale
      accessibilityRole="button"
      accessibilityLabel="Switch workspace"
      onPress={() => router.push("/workspace" as never)}
      style={styles.workspace}
    >
      <AreaFill area="today" />
      <View style={styles.initial}>
        <NText variant="title" color="#ffffff">
          {name.slice(0, 1).toUpperCase()}
        </NText>
      </View>
      <View style={styles.who}>
        <NText variant="heading" color="#ffffff" numberOfLines={1}>
          {name}
        </NText>
        <NText variant="small" color="#ffffff">
          Switch workspace
        </NText>
      </View>
      <LedgerIcon name="chevron" size={24} color="#ffffff" />
    </PressableScale>
  );
}

function Tile({
  item,
  area,
}: {
  item: MobileNavItem;
  area: AreaName;
}): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  return (
    <View style={styles.cell}>
      <PressableScale
        accessibilityRole="button"
        accessibilityLabel={item.label}
        onPress={() => {
          haptic.selection();
          router.push(item.route as never);
        }}
        style={styles.tile}
      >
        <AreaTile name={item.icon} area={area} />
        <NText
          variant="caption"
          color={colors.textPrimary}
          numberOfLines={2}
          style={styles.label}
        >
          {item.label}
        </NText>
      </PressableScale>
    </View>
  );
}

export function MenuScreen(): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const queryClient = useQueryClient();
  const taxName = useTaxName();
  const emailIn = useInboundEmail();
  const noEmailIn =
    emailIn.data?.enabled === false || isForbidden(emailIn.error);
  const [query, setQuery] = useState("");
  const wanted = query.trim().toLowerCase();

  const sections = MENU_SECTIONS.map((section) => {
    const label = sectionLabel(section, taxName);
    return {
      id: section.id as AreaName,
      label,
      items: section.items.filter(
        (entry) =>
          (entry.id !== "email-in" || !noEmailIn) &&
          (!wanted ||
            entry.label.toLowerCase().includes(wanted) ||
            label.toLowerCase().includes(wanted)),
      ),
    };
  }).filter((section) => section.items.length > 0);

  return (
    <ScreenShell route="/menu" title="Menu">
      <WorkspaceCard />
      <TextField
        value={query}
        onChangeText={setQuery}
        placeholder="Find a page"
        accessibilityLabel="Find a page"
        autoCorrect={false}
        returnKeyType="search"
      />
      {sections.length === 0 ? (
        <NText variant="body" color={colors.textSecondary}>
          No page by that name
        </NText>
      ) : null}
      {sections.map((section, index) => (
        <Animated.View
          key={section.id}
          entering={FadeInDown.delay(motion.stagger * 2 * index).springify()}
        >
          <Card>
            <NText
              variant="heading"
              color={colors.textPrimary}
              accessibilityRole="header"
              style={styles.heading}
            >
              {section.label}
            </NText>
            <View style={styles.grid}>
              {section.items.map((item) => (
                <Tile key={item.id} item={item} area={section.id} />
              ))}
            </View>
          </Card>
        </Animated.View>
      ))}
      <Button
        variant="ghost"
        onPress={async () => {
          await signOut();
          clearWorkspace();
          queryClient.clear();
          router.replace("/sign-in");
        }}
        style={styles.signOut}
      >
        Sign out
      </Button>
    </ScreenShell>
  );
}

const styles = StyleSheet.create({
  workspace: {
    flexDirection: "row",
    alignItems: "center",
    gap: 14,
    padding: 18,
    borderRadius: radius.card,
    overflow: "hidden",
  },
  initial: {
    width: 52,
    height: 52,
    borderRadius: 26,
    alignItems: "center",
    justifyContent: "center",
    backgroundColor: "rgba(255,255,255,0.2)",
  },
  who: { flex: 1, minWidth: 0 },
  heading: { marginBottom: 12 },
  grid: { flexDirection: "row", flexWrap: "wrap", rowGap: 16 },
  cell: { width: "25%", alignItems: "center" },
  tile: { alignItems: "center", gap: 8, paddingHorizontal: 2 },
  label: { textAlign: "center", fontWeight: "600" },
  signOut: { alignSelf: "center" },
});
