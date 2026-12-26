//! Menu: the workspace at the top, a search for any page, then every page in the
//! web's sections, each area in its own colour (ADR-0017) with our own icons.

import React, { useState } from "react";
import { StyleSheet, View } from "react-native";
import { useRouter } from "expo-router";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import Animated, { FadeInDown } from "react-native-reanimated";
import { financeV2Api, type Firm } from "@finops/api-client";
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
import { countDeviceDrafts, forgetDeviceDrafts } from "../../lib/device-drafts";
import { useFirms } from "../../lib/firm";
import { MENU_SECTIONS, sectionLabel, type MobileNavItem } from "../../lib/nav";
import { workspaceKeys } from "../../lib/query";
import { isForbidden, useInboundEmail } from "../../lib/settings";
import { useTaxName } from "../../lib/standard-hooks";
import { useActiveTenant } from "../../lib/ui-hooks";
import { clearWorkspace } from "../../lib/workspace";
import { confirmFirst } from "../sales/parts";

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

/** Shown only to a person who belongs to an accounting firm. */
function ClientsRow({ firms }: { firms: Firm[] }): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  // The server counts every client of the firm. Staff see only the ones they
  // are on, so for them the number would promise more than the list holds.
  const clients = firms.some((firm) => firm.firm_role === "STAFF")
    ? null
    : firms.reduce((sum, firm) => sum + firm.clients, 0);
  return (
    <Card>
      <PressableScale
        scale="row"
        accessibilityRole="button"
        accessibilityLabel="Clients"
        onPress={() => {
          haptic.selection();
          router.push("/firm" as never);
        }}
        style={styles.clients}
      >
        <AreaTile name="customers" area="contacts" size={44} />
        <View style={styles.who}>
          <NText variant="strong" color={colors.textPrimary}>
            Clients
          </NText>
          <NText variant="small" color={colors.textTertiary} numberOfLines={1}>
            {firms.map((firm) => firm.name).join(" · ")}
          </NText>
        </View>
        {clients === null ? null : (
          <NText variant="strong" color={colors.textSecondary}>
            {String(clients)}
          </NText>
        )}
        <LedgerIcon name="chevron" size={20} color={colors.textTertiary} />
      </PressableScale>
    </Card>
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
  const firms = useFirms();
  const [query, setQuery] = useState("");
  const wanted = query.trim().toLowerCase();
  const showClients =
    (firms.data?.length ?? 0) > 0 && (!wanted || "clients".includes(wanted));

  const end = async () => {
    // While it is still known whose they are.
    await forgetDeviceDrafts().catch(() => undefined);
    await signOut();
    clearWorkspace();
    queryClient.clear();
    router.replace("/sign-in");
  };
  const leave = async () => {
    const drafts = await countDeviceDrafts().catch(() => 0);
    if (drafts === 0) return end();
    confirmFirst(
      drafts === 1
        ? "Sign out and delete the draft on this phone?"
        : `Sign out and delete the ${drafts} drafts on this phone?`,
      "Sign out",
      () => void end(),
      { destructive: true },
    );
  };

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
      {showClients ? <ClientsRow firms={firms.data ?? []} /> : null}
      {sections.length === 0 && !showClients ? (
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
        onPress={() => void leave()}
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
  clients: { flexDirection: "row", alignItems: "center", gap: 12 },
  heading: { marginBottom: 12 },
  grid: { flexDirection: "row", flexWrap: "wrap", rowGap: 16 },
  cell: { width: "25%", alignItems: "center" },
  tile: { alignItems: "center", gap: 8, paddingHorizontal: 2 },
  label: { textAlign: "center", fontWeight: "600" },
  signOut: { alignSelf: "center" },
});
