import React, { useMemo, useSyncExternalStore } from "react";
import { View } from "react-native";
import { useRouter } from "expo-router";
import { useQuery } from "@tanstack/react-query";
import { ListRow, NText, useTheme } from "@finops/ui-native";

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

/** Switch workspace — the screen.workspace surface. Selecting a mapping
 * restarts scoped queries against the chosen tenant. */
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
    <ScreenShell title="Switch workspace">
      <NText variant="body" color={colors.textSecondary}>
        Queries restart against the workspace you choose.
      </NText>
      {tenants.error ? (
        <NText variant="small" color={colors.dangerDefault}>
          {queryError(tenants.error)}
        </NText>
      ) : null}
      <View style={{ gap: 4 }}>
        {mappings.map((m) => {
          const label = m.label ?? m.name ?? "Workspace";
          const active = m.tenant_id === workspace?.tenant_id;
          return (
            <ListRow
              key={m.tenant_id}
              title={label}
              subtitle={active ? "Signed in" : m.tenant_id}
              status={active ? { label: "Current", tone: "accent" } : undefined}
              initials={initials(label)}
              onPress={() => {
                if (!active) selectWorkspace(m.tenant_id);
                router.back();
              }}
            />
          );
        })}
        {mappings.length === 0 && !tenants.isPending ? (
          <NText variant="body" color={colors.textSecondary}>
            No workspaces available for this account.
          </NText>
        ) : null}
      </View>
    </ScreenShell>
  );
}
