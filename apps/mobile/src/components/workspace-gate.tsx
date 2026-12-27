//! Holds the signed-in app until the active workspace is known.
//!
//! Every tenant-scoped request names its workspace in `x-tenant-id`. A request
//! sent without it is answered from the caller's oldest membership, so a person
//! in several workspaces could read or write the wrong books. Nothing below
//! this gate mounts until either the choice restored at boot or the membership
//! list has named the workspace.

import React, { useEffect, useSyncExternalStore } from "react";
import { View } from "react-native";
import { useQuery } from "@tanstack/react-query";
import { ErrorState, useTheme } from "@finops/ui-native";

import { accountingApi } from "../lib/api";
import { getEntityProfile } from "../lib/preferences";
import { stale, workspaceKeys } from "../lib/query";
import { queryError } from "../lib/ui-hooks";
import {
  activeWorkspace,
  onWorkspaceChange,
  resolveActiveWorkspace,
} from "../lib/workspace";

export function WorkspaceGate({
  children,
}: {
  children: React.ReactNode;
}): React.JSX.Element {
  const { colors } = useTheme();
  const workspace = useSyncExternalStore(
    onWorkspaceChange,
    activeWorkspace,
    activeWorkspace,
  );
  const tenants = useQuery({
    queryKey: workspaceKeys.tenants(),
    queryFn: ({ signal }) => accountingApi.tenants({ signal }),
    staleTime: stale.tenants,
  });
  const { data } = tenants;

  // Resolved after the fetch settles, never inside it: replacing a restored
  // choice that is no longer a membership cancels every query in flight.
  useEffect(() => {
    if (data) resolveActiveWorkspace(data);
  }, [data]);

  // Every form dates by the workspace's own day, so its profile (which names the
  // time zone) is read as the app opens. Nothing waits for it.
  useQuery({
    queryKey: workspaceKeys.entityProfile(),
    queryFn: ({ signal }) => getEntityProfile({ signal }),
    staleTime: stale.tenants,
    enabled: workspace !== null,
  });

  // A restored choice is enough to start: the server refuses it if the
  // membership has gone. Someone with no membership has nothing to scope.
  const noMemberships = data !== undefined && data.tenant_mappings.length === 0;
  if (workspace !== null || noMemberships) return <>{children}</>;

  return (
    <View
      style={{
        flex: 1,
        justifyContent: "center",
        backgroundColor: colors.bgBase,
      }}
    >
      {tenants.isError ? (
        <ErrorState
          title="Couldn’t open your workspace"
          body={queryError(tenants.error)}
          onRetry={() => void tenants.refetch()}
        />
      ) : null}
    </View>
  );
}
