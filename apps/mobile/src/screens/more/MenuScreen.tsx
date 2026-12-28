//! More: the workspace at the top, a search for any page, then one row for each
//! part of the business. A row opens that part's own page; the pages themselves
//! are never all shown at once.

import React, { useState } from "react";
import { StyleSheet, View } from "react-native";
import { useRouter } from "expo-router";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { financeV2Api, type Firm } from "@finops/api-client";
import { radius } from "@finops/design-tokens";
import {
  AreaFill,
  Button,
  Card,
  LedgerIcon,
  NText,
  PressableScale,
  TextField,
  useTheme,
} from "@finops/ui-native";

import { PlaceRow } from "../../components/place-row";
import { ScreenShell } from "../../components/shell";
import { signOut } from "../../lib/auth";
import { countDeviceDrafts, forgetDeviceDrafts } from "../../lib/device-drafts";
import { useFirms } from "../../lib/firm";
import { MORE_ROWS } from "../../lib/nav";
import { workspaceKeys } from "../../lib/query";
import { useActiveTenant } from "../../lib/ui-hooks";
import { clearWorkspace } from "../../lib/workspace";
import { confirmFirst } from "../sales/parts";
import { useMenuSections } from "./sections";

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
  const router = useRouter();
  // The server counts every client of the firm. Staff see only the ones they
  // are on, so for them the number would promise more than the list holds.
  const clients = firms.some((firm) => firm.firm_role === "STAFF")
    ? undefined
    : String(firms.reduce((sum, firm) => sum + firm.clients, 0));
  return (
    <Card style={styles.rows}>
      <PlaceRow
        icon="customers"
        area="contacts"
        name="Clients"
        about={firms.map((firm) => firm.name).join(" · ")}
        end={clients}
        onPress={() => router.push("/firm" as never)}
      />
    </Card>
  );
}

export function MenuScreen(): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const queryClient = useQueryClient();
  const sections = useMenuSections();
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

  const found = wanted
    ? sections.flatMap((section) =>
        [...section.pages, ...section.inner]
          .filter((page) =>
            [page.label, page.name, section.label].some((words) =>
              words.toLowerCase().includes(wanted),
            ),
          )
          .map((page) => ({ page, area: section.id })),
      )
    : [];

  return (
    <ScreenShell route="/menu" title="More">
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
      {wanted && found.length === 0 && !showClients ? (
        <NText variant="body" color={colors.textSecondary}>
          No page by that name
        </NText>
      ) : null}
      {wanted ? (
        found.length > 0 ? (
          <Card style={styles.rows}>
            {found.map(({ page, area }) => (
              <PlaceRow
                key={page.id}
                icon={page.icon}
                area={area}
                name={page.name}
                about={page.about}
                onPress={() => router.push(page.route as never)}
              />
            ))}
          </Card>
        ) : null
      ) : (
        <Card style={styles.rows}>
          {MORE_ROWS.map((row) => (
            <PlaceRow
              key={row.id}
              icon={row.icon}
              area={row.id}
              name={
                sections.find((section) => section.id === row.id)?.label ?? ""
              }
              about={row.about}
              onPress={() =>
                router.push((row.start ?? `/menu/${row.id}`) as never)
              }
            />
          ))}
        </Card>
      )}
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
  rows: { paddingVertical: 8 },
  signOut: { alignSelf: "center" },
});
