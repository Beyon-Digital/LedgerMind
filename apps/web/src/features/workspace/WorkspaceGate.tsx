//! Holds the signed-in app until the active workspace is known.
//!
//! Every tenant-scoped request names its workspace in `x-tenant-id`. A request
//! sent without it is answered from the caller's oldest membership, so a person
//! in several workspaces could read or write the wrong books. Nothing inside
//! this gate mounts until either the choice stored in this browser or the
//! membership list has named the workspace.

import { useSyncExternalStore } from "react";
import { useQuery } from "@tanstack/react-query";
import { Button, InlineError } from "@finops/ui/primitives";

import { accountingApi } from "../../lib/accounting-api";
import { activeWorkspace, onWorkspaceChange } from "../../lib/active-workspace";
import { getEntityProfile } from "../../lib/preferences";
import { stale, workspaceKeys } from "../../lib/query";

export function WorkspaceGate({ children }: { children: React.ReactNode }): React.JSX.Element {
  const workspace = useSyncExternalStore(onWorkspaceChange, activeWorkspace);
  // `accountingApi.tenants` resolves the active workspace as the list arrives.
  const tenants = useQuery({
    queryKey: workspaceKeys.tenants(),
    staleTime: stale.tenants,
    queryFn: ({ signal }) => accountingApi.tenants({ signal }),
  });

  // Every form dates by the workspace's own day, so its profile (which names the
  // time zone) is read as the app opens. Nothing waits for it.
  useQuery({
    queryKey: workspaceKeys.entityProfile(),
    staleTime: stale.tenants,
    queryFn: ({ signal }) => getEntityProfile({ signal }),
    enabled: workspace !== null,
  });

  // A stored choice is enough to start: the server refuses it if the
  // membership has gone. Someone with no membership has nothing to scope.
  const noMemberships = tenants.data !== undefined && tenants.data.tenant_mappings.length === 0;
  if (workspace !== null || noMemberships) return <>{children}</>;

  return (
    <main className="flex min-h-dvh items-center justify-center bg-bg px-4 text-text">
      {tenants.isError ? (
        <InlineError
          message="Your workspace could not open."
          action={
            <Button size="compact" onClick={() => void tenants.refetch()}>
              Try again
            </Button>
          }
        />
      ) : null}
    </main>
  );
}
