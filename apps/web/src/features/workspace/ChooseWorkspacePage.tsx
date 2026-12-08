//! `screen.choose-workspace`: where a finished sign-in lands. An account that
//! already belongs to workspaces picks one here; only an account with none is
//! sent on to onboarding.

import { useEffect } from "react";
import { useQuery } from "@tanstack/react-query";
import { ArrowLeft, ChevronRight, LogOut, Plus } from "@finops/ui/icons";
import { Button, IconChip, InlineError, Skeleton } from "@finops/ui/primitives";

import { accountingApi } from "../../lib/accounting-api";
import { selectWorkspace } from "../../lib/active-workspace";
import { signOut } from "../../lib/auth";
import { workspaceKeys } from "../../lib/query";
import { initialsOf } from "../settings/team-roles";
import { historyDepth, navigate, replace } from "../../lib/router";

function open(tenantId: string): void {
  selectWorkspace(tenantId);
  replace("/app/home");
}

export function ChooseWorkspacePage(): React.JSX.Element {
  const tenants = useQuery({
    queryKey: workspaceKeys.tenants(),
    queryFn: ({ signal }) => accountingApi.tenants({ signal }),
    // Nothing is cached: onboarding opens from here, and the list the shell
    // reads afterwards must include the workspace created there.
    staleTime: 0,
    gcTime: 0,
  });
  const mappings = tenants.data?.tenant_mappings ?? [];
  // Only a fresh, successful, empty answer means "no workspace yet".
  const none = tenants.isSuccess && !tenants.isFetching && mappings.length === 0;

  useEffect(() => {
    if (none) replace("/app/onboarding");
  }, [none]);

  return (
    <main className="flex min-h-dvh flex-col items-center justify-center bg-bg px-4 py-12 text-text">
      <div className="flex w-full max-w-md flex-col gap-6">
        <div className="flex items-center gap-2">
          {historyDepth() > 0 ? (
            <Button
              variant="ghost"
              size="icon"
              aria-label="Back"
              title="Back"
              onClick={() => window.history.back()}
            >
              <ArrowLeft aria-hidden="true" />
            </Button>
          ) : null}
          <h1 className="m-0 text-2xl font-semibold">Choose a workspace</h1>
        </div>
        {tenants.isError ? (
          <InlineError
            message="Your workspaces could not load."
            action={
              <Button size="compact" onClick={() => void tenants.refetch()}>
                Try again
              </Button>
            }
          />
        ) : mappings.length === 0 ? (
          <div role="status" aria-label="Loading your workspaces" className="flex flex-col gap-2">
            <Skeleton className="h-11" />
            <Skeleton className="h-11" />
          </div>
        ) : (
          <>
            <ul className="flex flex-col">
              {mappings.map((mapping) => (
                <li key={mapping.tenant_id} className="border-b border-border">
                  <Button
                    variant="ghost"
                    className="h-12 w-full justify-start gap-3"
                    onClick={() => open(mapping.tenant_id)}
                  >
                    <IconChip
                      initials={initialsOf(mapping.label ?? mapping.name ?? mapping.tenant_id)}
                      size="sm"
                    />
                    <span className="min-w-0 flex-1 truncate text-left">
                      {mapping.label ?? mapping.name ?? mapping.tenant_id}
                    </span>
                    <ChevronRight aria-hidden="true" />
                  </Button>
                </li>
              ))}
            </ul>
            <Button onClick={() => navigate("/app/onboarding")}>
              <Plus aria-hidden="true" />
              Create a new workspace
            </Button>
          </>
        )}
        <Button
          variant="ghost"
          className="self-start"
          onClick={() => void signOut().catch(() => undefined)}
        >
          <LogOut aria-hidden="true" />
          Sign out
        </Button>
      </div>
    </main>
  );
}
