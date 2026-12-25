//! `/app/firm/join?token=...`: where a person lands from a partner's invite
//! link. It joins the firm and goes on to Clients. The sign-in gate remembers
//! the full return path (query included), so the token survives sign-in. The
//! token is single use: it is sent exactly once per attempt, and a retry is
//! offered only when the server could not have spent it (a network or server
//! failure, never a 403 or 404).

import { useEffect, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { ApiError, firmApi, type FirmMembership } from "@finops/api-client";
import { PageHeader } from "@finops/ui";
import { Button, EmptyState, InlineError, toast } from "@finops/ui/primitives";

import { workspaceKeys } from "../../lib/query";
import { navigate, replace } from "../../lib/router";
import { DEAD_LINK, GENERIC_ERROR, chooseFirm, firmKeys } from "./api";

const TITLE = "Join a firm";
const PAGE = "mx-auto flex w-full max-w-md flex-col gap-4 py-6";

type State = { kind: "missing" } | { kind: "loading" } | { kind: "failed"; status: number | null };

/** One in-flight accept per token, so StrictMode's double effect (or a quick
 * remount) can never submit a single-use token twice. Dropped once it settles. */
const inFlight = new Map<string, Promise<FirmMembership>>();

function accept(token: string): Promise<FirmMembership> {
  const existing = inFlight.get(token);
  if (existing) return existing;
  const promise = firmApi.acceptMemberLink(token).finally(() => {
    inFlight.delete(token);
  });
  inFlight.set(token, promise);
  return promise;
}

function GoHome(): React.JSX.Element {
  return (
    <div>
      <Button variant="secondary" onClick={() => navigate("/app/home")}>
        Go to Home
      </Button>
    </div>
  );
}

export function FirmJoinPage(): React.JSX.Element {
  const queryClient = useQueryClient();
  // Read once: the page leaves for Clients as soon as the firm is joined.
  const [token] = useState<string | null>(() =>
    new URLSearchParams(window.location.search).get("token"),
  );
  const [state, setState] = useState<State>(token ? { kind: "loading" } : { kind: "missing" });

  const run = (value: string, isLive: () => boolean) => {
    accept(value)
      .then(async (firm) => {
        if (!isLive()) return;
        chooseFirm(firm.id);
        // Clients, and the menu entry for it, read this list.
        await queryClient.invalidateQueries({ queryKey: firmKeys.firms() });
        void queryClient.invalidateQueries({ queryKey: workspaceKeys.tenants() });
        if (!isLive()) return;
        toast.success(`You joined ${firm.name}`);
        // Replaced, so the spent token is out of the address bar and history.
        replace("/app/firm");
      })
      .catch((error: unknown) => {
        if (isLive()) {
          setState({ kind: "failed", status: error instanceof ApiError ? error.status : null });
        }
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

  return (
    <div className={PAGE}>
      <PageHeader title={TITLE} />
      {state.kind === "loading" ? (
        <p role="status" className="text-base text-text-2">
          Checking your invitation…
        </p>
      ) : state.kind === "missing" ? (
        <EmptyState
          icon="link"
          message="This link is incomplete. Ask a partner for a new one."
          action={<GoHome />}
        />
      ) : state.status === 403 || state.status === 404 ? (
        <>
          <InlineError message={DEAD_LINK} />
          <GoHome />
        </>
      ) : (
        <InlineError
          message={GENERIC_ERROR}
          action={
            <Button
              size="compact"
              onClick={() => {
                if (!token) return;
                setState({ kind: "loading" });
                run(token, () => true);
              }}
            >
              Try again
            </Button>
          }
        />
      )}
    </div>
  );
}
