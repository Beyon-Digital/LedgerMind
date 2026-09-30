import React, { useCallback, useMemo, useState, useSyncExternalStore } from "react";
import { StyleSheet, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import {
  DrawerContentScrollView,
  type DrawerContentComponentProps,
} from "expo-router/drawer";
import { Drawer } from "expo-router/drawer";
import { usePathname, useRouter } from "expo-router";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Avatar,
  Divider,
  ListRow,
  NavItem,
  NavSection,
  NText,
  useTheme,
  WorkspaceSwitcher,
} from "@finops/ui-native";

import { accountingApi, type TenantsPayload } from "../../lib/api";
import { onAuthChange, readAccessToken, signOut } from "../../lib/auth";
import {
  activeWorkspace,
  clearWorkspace,
  onWorkspaceChange,
  resolveActiveWorkspace,
  selectWorkspace,
} from "../../lib/workspace";
import { stale, workspaceKeys } from "../../lib/query";
import { NAV_GROUPS, TAIL_ITEMS, activeNavId } from "../../lib/nav";
import { queryError } from "../../lib/ui-hooks";
import { LogoMark } from "../../components/shell";

function useTenants() {
  return useQuery({
    queryKey: workspaceKeys.tenants(),
    queryFn: async ({ signal }) => {
      const payload: TenantsPayload = await accountingApi.tenants({ signal });
      resolveActiveWorkspace(payload);
      return payload;
    },
    staleTime: stale.tenants,
    enabled: !!readAccessToken(),
  });
}

function initials(label: string): string {
  return label
    .split(/\s+/)
    .map((w) => w[0] ?? "")
    .join("")
    .slice(0, 2)
    .toUpperCase() || "LM";
}

function AppDrawer(props: DrawerContentComponentProps): React.JSX.Element {
  const { colors } = useTheme();
  const pathname = usePathname();
  const router = useRouter();
  const queryClient = useQueryClient();
  const tenants = useTenants();
  const workspace = useSyncExternalStore(
    onWorkspaceChange,
    activeWorkspace,
    activeWorkspace,
  );
  const activeId = activeNavId(pathname);
  const [picking, setPicking] = useState(false);
  const insets = useSafeAreaInsets();

  const mappings = useMemo(
    () =>
      (tenants.data?.tenant_mappings ?? []).map((m) => ({
        tenant_id: m.tenant_id,
        label: m.label ?? m.name ?? "Workspace",
      })),
    [tenants.data],
  );

  const go = useCallback(
    (route: string) => {
      props.navigation.closeDrawer();
      router.push(route as never);
    },
    [props.navigation, router],
  );

  return (
    <View style={[styles.drawer, { backgroundColor: colors.surfacePrimary }]}>
      <View style={[styles.drawerHead, { paddingTop: insets.top + 12 }]}>
        {mappings.length > 0 ? (
          <WorkspaceSwitcher
            name={workspace?.label ?? "Workspace"}
            meta={picking ? "Choose a workspace" : "Active workspace"}
            initials={initials(workspace?.label ?? "LedgerMind")}
            onPress={() => setPicking((v) => !v)}
          />
        ) : (
          <View style={{ flexDirection: "row", alignItems: "center", gap: 10, flex: 1 }}>
            <LogoMark size={26} />
            <NText variant="headingSm" color={colors.textPrimary}>
              LedgerMind
            </NText>
          </View>
        )}
      </View>
      {picking ? (
        <View style={{ paddingHorizontal: 12, marginBottom: 4 }}>
          {mappings.map((m) => (
            <ListRow
              key={m.tenant_id}
              initials={initials(m.label)}
              title={m.label}
              status={
                m.tenant_id === workspace?.tenant_id
                  ? { label: "Active", tone: "accent" }
                  : undefined
              }
              onPress={() => {
                setPicking(false);
                selectWorkspace(m.tenant_id);
                props.navigation.closeDrawer();
              }}
            />
          ))}
        </View>
      ) : null}
      {tenants.error ? (
        <NText variant="small" color={colors.dangerDefault} style={{ paddingHorizontal: 16 }}>
          {queryError(tenants.error)}
        </NText>
      ) : null}
      <DrawerContentScrollView
        {...props}
        contentContainerStyle={styles.drawerBody}
        scrollEnabled
      >
        {NAV_GROUPS.map((group) => (
          <NavSection key={group.id} label={group.label}>
            {group.items.map((item) => (
              <NavItem
                key={item.id}
                item={item}
                active={activeId === item.id}
                onPress={() => go(item.route)}
              />
            ))}
          </NavSection>
        ))}
        <Divider style={{ marginVertical: 4 }} />
        <NavSection>
          {TAIL_ITEMS.map((item) => (
            <NavItem
              key={item.id}
              item={item}
              active={activeId === item.id}
              onPress={() => go(item.route)}
            />
          ))}
        </NavSection>
      </DrawerContentScrollView>
      <View style={[styles.drawerFoot, { borderTopColor: colors.borderDefault }]}>
        <Avatar initials={initials(workspace?.label ?? "LM")} size={30} />
        <View style={{ flex: 1 }}>
          <NText variant="smallMedium" color={colors.textPrimary}>
            {workspace?.label ?? "Workspace"}
          </NText>
          <NText variant="caption" color={colors.textTertiary}>
            Signed in
          </NText>
        </View>
        <NText
          variant="smallMedium"
          color={colors.accentStrong}
          onPress={async () => {
            await signOut();
            clearWorkspace();
            queryClient.clear();
            router.replace("/sign-in");
          }}
        >
          Sign out
        </NText>
      </View>
    </View>
  );
}

export default function AppLayout(): React.JSX.Element {
  const { colors, resolved } = useTheme();
  const token = useSyncExternalStore(onAuthChange, readAccessToken, readAccessToken);
  const router = useRouter();

  React.useEffect(() => {
    if (!token) router.replace("/sign-in");
  }, [token, router]);
  if (!token) return <View style={{ flex: 1, backgroundColor: colors.bgBase }} />;

  return (
    <Drawer
      drawerContent={(props) => <AppDrawer {...props} />}
      screenOptions={{
        headerShown: false,
        drawerType: "front",
        swipeEnabled: true,
        swipeEdgeWidth: 44,
        overlayColor:
          resolved === "dark" ? "rgba(0,0,0,0.6)" : "rgba(15,23,42,0.35)",
        drawerStyle: { width: 320 },
      }}
    />
  );
}

const styles = StyleSheet.create({
  drawer: { flex: 1, width: 320 },
  drawerHead: {
    paddingHorizontal: 16,
    paddingBottom: 8,
  },
  drawerBody: { paddingHorizontal: 12, gap: 4, paddingBottom: 8 },
  drawerFoot: {
    flexDirection: "row",
    alignItems: "center",
    gap: 10,
    paddingHorizontal: 16,
    paddingVertical: 8,
    borderTopWidth: 1,
  },
});
