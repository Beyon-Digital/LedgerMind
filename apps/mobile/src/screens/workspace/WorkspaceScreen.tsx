//! UX v2.0.1 lifecycle lane — `screen.workspace` (switcher) and
//! `screen.workspace-empty`. Switching goes through `selectWorkspace` — the
//! shared mechanism that bumps the workspace epoch and wipes tenant-scoped
//! caches; nothing here fabricates a workspace or fakes balances.

import React, { useMemo, useSyncExternalStore } from "react";
import { View } from "react-native";
import { useRouter } from "expo-router";
import { useQuery } from "@tanstack/react-query";
import {
  Button,
  EmptyState,
  ListRow,
  NText,
  useTheme,
} from "@finops/ui-native";

import { accountingApi, type TenantsPayload } from "../../lib/api";
import { readAccessToken } from "../../lib/auth";
import {
  activeWorkspace,
  onWorkspaceChange,
  resolveActiveWorkspace,
  selectWorkspace,
} from "../../lib/workspace";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError } from "../../lib/ui-hooks";
import { ScreenShell } from "../../components/shell";

function initials(label: string): string {
  return (
    label
      .split(/\s+/)
      .map((w) => w[0] ?? "")
      .join("")
      .slice(0, 2)
      .toUpperCase() || "LM"
  );
}

export function WorkspaceScreen(): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const workspace = useSyncExternalStore(
    onWorkspaceChange,
    activeWorkspace,
    activeWorkspace,
  );
  const tenants = useQuery({
    queryKey: workspaceKeys.tenants(),
    queryFn: async ({ signal }) => {
      const payload: TenantsPayload = await accountingApi.tenants({ signal });
      resolveActiveWorkspace(payload);
      return payload;
    },
    staleTime: stale.tenants,
    enabled: !!readAccessToken(),
  });
  const mappings = useMemo(
    () => tenants.data?.tenant_mappings ?? [],
    [tenants.data],
  );

  return (
    <ScreenShell route="/workspace" title="Workspaces">
      <NText variant="body" color={colors.textSecondary}>
        Each workspace has its own books — queries restart against the one you
        pick.
      </NText>
      {tenants.error ? (
        <NText variant="small" color={colors.dangerDefault}>
          {queryError(tenants.error)}
        </NText>
      ) : null}
      {mappings.length === 0 && !tenants.isPending ? (
        // screen.workspace-empty — honest zero-membership state with a real
        // way forward.
        <EmptyState
          icon="workspace"
          title="No workspaces yet"
          body="Your account isn't a member of any workspace yet — create one to start the books."
          action={
            <Button
              variant="primary"
              onPress={() => router.push("/onboarding" as never)}
            >
              Create a workspace
            </Button>
          }
        />
      ) : (
        <View style={{ gap: 4 }}>
          {mappings.map((m) => {
            const label = m.label ?? m.name ?? "Workspace";
            const active = m.tenant_id === workspace?.tenant_id;
            const scopeLine =
              m.scopes && m.scopes.length > 0
                ? m.scopes.join(" · ")
                : m.tenant_id;
            return (
              <ListRow
                key={m.tenant_id}
                title={label}
                subtitle={active ? `Signed in · ${scopeLine}` : scopeLine}
                status={
                  active ? { label: "Current", tone: "accent" } : undefined
                }
                initials={initials(label)}
                onPress={() => {
                  if (!active) selectWorkspace(m.tenant_id);
                  router.back();
                }}
              />
            );
          })}
        </View>
      )}
      {mappings.length > 0 ? (
        <Button
          variant="secondary"
          style={{ marginTop: 14, alignSelf: "flex-start" }}
          onPress={() => router.push("/onboarding" as never)}
        >
          Create another workspace
        </Button>
      ) : null}
      <Button
        variant="ghost"
        icon="link"
        style={{ alignSelf: "flex-start" }}
        onPress={() => router.push("/join" as never)}
      >
        Join with an invite
      </Button>
    </ScreenShell>
  );
}
