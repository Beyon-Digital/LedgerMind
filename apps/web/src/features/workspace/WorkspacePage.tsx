//! UX v2.0.1 lifecycle lane — `screen.workspace` (the switcher) and
//! `screen.workspace-empty` when the account holds no memberships. Switching
//! goes through `selectWorkspace` — the shared mechanism that bumps the
//! workspace epoch and wipes tenant-scoped caches; nothing here fabricates
//! a workspace or fakes balances.

import { useQuery } from "@tanstack/react-query";
import { useSyncExternalStore } from "react";

import { Avatar, Badge, Button, CardShell, EmptyState, PageHeader, Text } from "@finops/ui";
import { accountingApi } from "../../lib/accounting-api";
import {
  activeTenantId,
  onWorkspaceChange,
  activeWorkspace,
  selectWorkspace,
} from "../../lib/active-workspace";
import { stale, workspaceKeys } from "../../lib/query";
import { isLocalRuntime } from "../../lib/runtime-config";
import { navigate } from "../../lib/router";
import { ErrorState } from "../common/States";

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

  const mappings = tenants.data?.tenant_mappings ?? [];
  const loaded = !tenants.isLoading;

  return (
    <div className="lm-page" style={{ maxWidth: 640 }}>
      <PageHeader
        title="Workspaces"
        subtitle="Each workspace has its own books — queries restart against the one you pick."
      />

      {loaded && mappings.length === 0 ? (
        // screen.workspace-empty — honest zero-membership state, with a real
        // way forward in runtimes that can provision.
        <EmptyState
          icon="inbox"
          title="No workspaces yet"
          body={
            isLocalRuntime()
              ? "This local build signs you into its single provisioned workspace — none was returned, so check that the embedded runtime is running."
              : "Your account isn't a member of any workspace yet — create one to start the books."
          }
          action={
            isLocalRuntime() ? undefined : (
              <Button variant="primary" onClick={() => navigate("/app/onboarding")}>
                Create a workspace
              </Button>
            )
          }
        />
      ) : (
        <CardShell
          title="Your workspaces"
          subtitle="You can switch any time — nothing you record moves between workspaces."
        >
          <div style={{ display: "flex", flexDirection: "column", gap: 4 }}>
            {mappings.map((mapping) => {
              const label = mapping.label ?? mapping.name ?? mapping.tenant_id;
              const active = mapping.tenant_id === current;
              const scopeLine =
                mapping.scopes && mapping.scopes.length > 0
                  ? mapping.scopes.join(" · ")
                  : mapping.tenant_id;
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
                      {mapping.tenant_id === live?.tenant_id
                        ? `Signed in · ${scopeLine}`
                        : scopeLine}
                    </Text>
                  </span>
                  {active ? <Badge tone="success">Current</Badge> : null}
                </button>
              );
            })}
          </div>
        </CardShell>
      )}

      {!isLocalRuntime() && loaded && mappings.length > 0 ? (
        <div style={{ marginTop: 16 }}>
          <Button variant="secondary" onClick={() => navigate("/app/onboarding")}>
            Create another workspace
          </Button>
        </div>
      ) : null}
    </div>
  );
}
