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
import { Button, ErrorState, Spinner, useTheme } from "@finops/ui-native";

import { accountingApi } from "../lib/api";
import { signOut } from "../lib/auth";
import { getEntityProfile } from "../lib/preferences";
import { stale, workspaceKeys } from "../lib/query";
import { queryError } from "../lib/ui-hooks";
import {
  activeWorkspace,
  onWorkspaceChange,
  resolveActiveWorkspace,
} from "../lib/workspace";

/** How long the list may take. A server that cannot be reached does not refuse:
 * the phone waits a minute or more for each try, with nothing to show. */
export const OPEN_WITHIN_MS = 15_000;

class NoAnswerInTime extends TypeError {
  constructor() {
    super("Can’t reach the server.");
    this.name = "NoAnswerInTime";
  }
}

/** The workspace list, or `NoAnswerInTime`. The clock covers all of it, a
 * session being renewed first included. */
function listInTime(signal: AbortSignal) {
  const stop = new AbortController();
  type List = Awaited<ReturnType<typeof accountingApi.tenants>>;
  return new Promise<List>((resolve, reject) => {
    const giveUp = (reason: unknown) => {
      reject(reason);
      stop.abort();
    };
    const cancelled = () => giveUp(new Error("Cancelled"));
    const timer = setTimeout(
      () => giveUp(new NoAnswerInTime()),
      OPEN_WITHIN_MS,
    );
    signal.addEventListener("abort", cancelled);
    accountingApi
      .tenants({ signal: stop.signal })
      .then(resolve, reject)
      .finally(() => clearTimeout(timer));
    stop.signal.addEventListener("abort", () => clearTimeout(timer));
  });
}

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
    queryFn: ({ signal }) => listInTime(signal),
    staleTime: stale.tenants,
    // The person has waited long enough: they choose whether to wait again.
    retry: (failed, error) => failed < 1 && !(error instanceof NoAnswerInTime),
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
  // membership has gone. Someone with no membership has nothing to scope: the
  // tabs show them `NoWorkspace`, and the pages of their own still open.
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
      {tenants.isError && !tenants.isFetching ? (
        <>
          <ErrorState
            title="Couldn’t open your workspace"
            body={queryError(tenants.error)}
            onRetry={() => void tenants.refetch()}
          />
          <Button
            variant="ghost"
            style={{ alignSelf: "center" }}
            onPress={() => void signOut()}
          >
            Sign out
          </Button>
        </>
      ) : (
        <View
          accessible
          accessibilityRole="progressbar"
          accessibilityLabel="Opening your workspace"
        >
          <Spinner size="large" />
        </View>
      )}
    </View>
  );
}
