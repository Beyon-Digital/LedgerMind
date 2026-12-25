//! `/app/join?token=...`: the page an invitee lands on from an owner's invite
//! link. The sign-in gate already remembers the full return path (query
//! included), so the token survives sign-in. The token is single use: it is
//! sent exactly once per attempt, and a retry is offered only when the server
//! could not have spent it (a network or server failure, never a 403/404).

import { useEffect, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { ArrowRight } from "@finops/ui/icons";
import { ApiError, firmApi } from "@finops/api-client";
import { Button, IconChip, InlineError } from "@finops/ui/primitives";

import { selectWorkspace } from "../../lib/active-workspace";
import { workspaceKeys } from "../../lib/query";
import { navigate, replace, useSearch } from "../../lib/router";
import { isLocalRuntime } from "../../lib/runtime-config";
import { firmKeys } from "../firm/api";
import { roleLabel } from "../settings/team-roles";
import { acceptInvitation } from "../suite/api";
import "./join.css";

type Joined = { id: string; name: string };
type State =
  | { kind: "missing" }
  | { kind: "loading" }
  | { kind: "joined"; workspace: Joined }
  | { kind: "failed"; status: number | null };

/** One in-flight accept per token, so StrictMode's double effect (or a quick
 * remount) can never submit a spent token twice. Dropped once it settles. */
const inFlight = new Map<string, Promise<Joined>>();

function accept(token: string): Promise<Joined> {
  const existing = inFlight.get(token);
  if (existing) return existing;
  const promise = acceptInvitation(token)
    .then((workspace) => ({ id: workspace.id, name: workspace.name }))
    .finally(() => {
      inFlight.delete(token);
    });
  inFlight.set(token, promise);
  return promise;
}

function failure(error: unknown): State {
  return { kind: "failed", status: error instanceof ApiError ? error.status : null };
}

const MESSAGES: Record<number, string> = {
  403: "This link has already been used, has expired or was cancelled. Ask the owner for a new one.",
  404: "We couldn't find that invitation.",
};

/** What becoming an owner means where a firm works: its people hold the
 * workspace through it. Only an owner is told; the server refuses anyone else. */
function FirmsHere({ workspace }: { workspace: string }): React.JSX.Element | null {
  const firms = useQuery({
    queryKey: firmKeys.ofWorkspace(workspace),
    queryFn: ({ signal }) => firmApi.workspaceFirms(workspace, { signal }),
    enabled: !isLocalRuntime(),
    retry: false,
  });
  if (!firms.data?.length) return null;
  return (
    <ul className="m-0 flex max-w-reading list-none flex-col gap-3 p-0">
      {firms.data.map((firm) => (
        <li key={firm.firm_id} className="text-base text-text-2">
          {`You’re an owner. The people of ${firm.name} now work here under the firm, as ${roleLabel(firm.highest_role)} at most. You can change that or end the firm in Settings, under Team.`}
          {firm.direct.length > 0
            ? ` ${firm.direct.length} of them ${firm.direct.length === 1 ? "has" : "have"} access of their own.`
            : null}
        </li>
      ))}
    </ul>
  );
}

export function JoinPage(): React.JSX.Element {
  const queryClient = useQueryClient();
  const search = useSearch();
  // Read once: the address bar is cleared after a successful join.
  const [token, setToken] = useState<string | null>(() =>
    new URLSearchParams(window.location.search).get("token"),
  );
  const [state, setState] = useState<State>(token ? { kind: "loading" } : { kind: "missing" });

  // A different invitation link opened while this page is already showing.
  useEffect(() => {
    const next = new URLSearchParams(search).get("token");
    if (next && next !== token) {
      setToken(next);
      setState({ kind: "loading" });
    }
  }, [search, token]);

  const run = (value: string, isLive: () => boolean) => {
    accept(value)
      .then((workspace) => {
        if (!isLive()) return;
        setState({ kind: "joined", workspace });
        // The token is spent: take it out of the address bar and history.
        replace("/app/join");
        void queryClient.invalidateQueries({ queryKey: workspaceKeys.tenants() });
      })
      .catch((error: unknown) => {
        if (isLive()) setState(failure(error));
      });
  };

  // Once per token. StrictMode runs this effect twice; `accept` shares the
  // in-flight request, so the token is sent a single time.
  useEffect(() => {
    if (!token) return;
    let live = true;
    run(token, () => live);
    return () => {
      live = false;
    };
  }, [token]);

  const retry = () => {
    if (!token || state.kind !== "failed") return;
    setState({ kind: "loading" });
    run(token, () => true);
  };

  const openWorkspace = () => {
    if (state.kind !== "joined") return;
    selectWorkspace(state.workspace.id);
    navigate("/app/home");
  };

  return (
    <div className="lm-page lm-join">
      <div className="flex flex-col gap-4 py-8">
        {state.kind === "loading" ? (
          <>
            <IconChip icon="workspace" size="lg" />
            <h1>Joining the workspace</h1>
            <p role="status" className="text-base text-text-2">
              Checking your invitation…
            </p>
          </>
        ) : state.kind === "joined" ? (
          <>
            <IconChip icon="success" size="lg" tone="success" />
            <h1>You&rsquo;ve joined {state.workspace.name}</h1>
            <FirmsHere workspace={state.workspace.id} />
            <div>
              <Button variant="primary" onClick={openWorkspace}>
                <ArrowRight aria-hidden="true" />
                Open workspace
              </Button>
            </div>
          </>
        ) : state.kind === "missing" ? (
          <>
            <IconChip icon="link" size="lg" tone="muted" />
            <h1>This invitation link is incomplete</h1>
            <p className="text-base text-text-2">Ask the owner for a new link.</p>
            <div>
              <Button variant="secondary" onClick={() => navigate("/app/home")}>
                Go to Home
              </Button>
            </div>
          </>
        ) : (
          <>
            <IconChip icon="warning" size="lg" tone="danger" />
            <h1>We couldn&rsquo;t add you</h1>
            {state.status !== null && MESSAGES[state.status] ? (
              <>
                <InlineError message={MESSAGES[state.status] ?? ""} />
                <div>
                  <Button variant="secondary" onClick={() => navigate("/app/home")}>
                    Go to Home
                  </Button>
                </div>
              </>
            ) : (
              <InlineError
                message="Something went wrong. Try again."
                action={
                  <Button variant="secondary" size="compact" onClick={retry}>
                    Try again
                  </Button>
                }
              />
            )}
          </>
        )}
      </div>
    </div>
  );
}
