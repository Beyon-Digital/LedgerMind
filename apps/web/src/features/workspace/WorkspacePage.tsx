import { useQuery } from "@tanstack/react-query";
import { useSyncExternalStore } from "react";

import { Avatar, Badge, Text } from "@finops/ui";
import { accountingApi } from "../../lib/accounting-api";
import {
  activeTenantId,
  onWorkspaceChange,
  activeWorkspace,
  selectWorkspace,
} from "../../lib/active-workspace";
import { stale, workspaceKeys } from "../../lib/query";
import { Card, ErrorState } from "../common/States";

/** Workspace — the switch-workspace screen (screen.workspace). Desktop
 * shows the same list inside a modal; compact mode routes here. */
export function WorkspacePage(): React.JSX.Element {
  const tenants = useQuery({
    queryKey: workspaceKeys.tenants(),
    staleTime: stale.tenants,
    queryFn: ({ signal }) => accountingApi.tenants({ signal }),
  });
  const live = useSyncExternalStore(onWorkspaceChange, activeWorkspace);
  const current = activeTenantId();

  if (tenants.isError) {
    return <ErrorState error={tenants.error} onRetry={() => tenants.refetch()} />;
  }

  return (
    <div className="lm-page" style={{ maxWidth: 560 }}>
      <Text variant="body" color="secondary">
        Queries restart against the workspace you choose.
      </Text>
      <Card>
        <div style={{ display: "flex", flexDirection: "column", gap: 4 }}>
          {(tenants.data?.tenant_mappings ?? []).map((mapping) => {
            const label = mapping.label ?? mapping.name ?? mapping.tenant_id;
            const active = mapping.tenant_id === current;
            return (
              <button
                key={mapping.tenant_id}
                type="button"
                onClick={() => {
                  if (!active) selectWorkspace(mapping.tenant_id);
                }}
                className="fu-reset fu-row fu-row--clickable fu-focusable"
                style={{
                  display: "flex",
                  alignItems: "center",
                  gap: 12,
                  width: "100%",
                  padding: "12px 10px",
                  border: "none",
                  borderRadius: 12,
                  textAlign: "left",
                  background: "none",
                }}
              >
                <Avatar
                  initials={label.slice(0, 2).toUpperCase()}
                  size="md"
                  tone={active ? "accent" : "neutral"}
                />
                <span style={{ flex: 1, minWidth: 0 }}>
                  <Text variant="strong" color="primary" truncate>
                    {label}
                  </Text>
                  <Text variant="small" color="tertiary" truncate>
                    {mapping.tenant_id === live?.tenant_id ? "Signed in" : mapping.tenant_id}
                  </Text>
                </span>
                {active ? <Badge tone="success">Current</Badge> : null}
              </button>
            );
          })}
          {(tenants.data?.tenant_mappings ?? []).length === 0 && !tenants.isLoading ? (
            <Text variant="body" color="secondary">
              No workspaces available for this account.
            </Text>
          ) : null}
        </div>
      </Card>
    </div>
  );
}
