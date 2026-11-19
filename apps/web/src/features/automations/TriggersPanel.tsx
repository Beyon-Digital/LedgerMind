//! "Work the AI starts by itself": the three triggers, each with its state in
//! words, who it acts as, today's count against its cap, and one button to turn
//! it on or pause it. Whatever a trigger drafts waits for a person's approval.

import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";

import { Badge, Button, InlineError, Skeleton } from "@finops/ui/primitives";

import { sessionUserId } from "../../lib/auth-session";
import { listAutomations, type AutomationRead } from "../../lib/finance";
import { stale, workspaceKeys } from "../../lib/query";
import {
  STATUS_LABEL,
  TRIGGERS,
  TriggerError,
  dailyCap,
  findTrigger,
  latestTrigger,
  pauseTrigger,
  runsAs,
  runsToday,
  triggerStatus,
  turnOnTrigger,
  type TriggerDef,
  type TriggerFailure,
} from "../../lib/triggers";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";

const PROBLEM: Record<TriggerFailure, string> = {
  forbidden: "You don’t have permission to change this. Ask a workspace owner for access.",
  changed:
    "This changed while you were looking, so nothing was applied. The list is up to date; try again.",
  failed: "Could not change this. Nothing was applied, so you can try again.",
};

type Change = { def: TriggerDef; rows: readonly AutomationRead[]; to: "on" | "paused" };

export function TriggersPanel(): React.JSX.Element {
  const tenant = useActiveTenant();
  const queryClient = useQueryClient();
  const queryKey = workspaceKeys.automations(tenant);
  const automations = useQuery({
    queryKey,
    staleTime: stale.feed,
    queryFn: ({ signal }) => listAutomations({ signal }),
  });
  const [announce, setAnnounce] = useState("");
  const [problem, setProblem] = useState("");
  const me = sessionUserId();

  const refetch = () =>
    queryClient.fetchQuery({
      queryKey,
      queryFn: ({ signal }) => listAutomations({ signal }),
      staleTime: 0,
    });

  const change = useMutation({
    mutationFn: ({ def, rows, to }: Change) =>
      to === "on" ? turnOnTrigger(def, rows, refetch) : pauseTrigger(def.kind, rows, refetch),
    onSuccess: (_row, { def, to }) => {
      setProblem("");
      setAnnounce(`${def.title} ${to === "on" ? "turned on" : "paused"}`);
    },
    onError: (error) => {
      setAnnounce("");
      setProblem(PROBLEM[error instanceof TriggerError ? error.kind : "failed"]);
    },
    // Always read again: on success the row moved, on a conflict the list shows
    // what changed.
    onSettled: () => queryClient.invalidateQueries({ queryKey }),
  });

  const rows = automations.data ?? [];

  return (
    <section aria-labelledby="triggers-heading" className="flex flex-col gap-4">
      <div className="flex flex-col gap-1">
        <h2 id="triggers-heading" className="text-xl font-semibold text-text">
          Work the AI starts by itself
        </h2>
        <p className="max-w-prose-spec text-sm text-text-2">
          Each one acts as the person who turns it on, and only while they can still do the work.
        </p>
      </div>

      <p role="status" className="sr-only">
        {announce}
      </p>
      {problem ? <InlineError message={problem} /> : null}

      {automations.isLoading ? (
        <div className="flex flex-col gap-3" aria-busy="true" aria-label="Loading triggers">
          <Skeleton className="h-16" />
          <Skeleton className="h-16" />
          <Skeleton className="h-16" />
        </div>
      ) : automations.error ? (
        <InlineError
          message={queryError(automations.error)}
          action={
            <Button variant="secondary" size="compact" onClick={() => void automations.refetch()}>
              Try again
            </Button>
          }
        />
      ) : (
        <ul className="flex flex-col divide-y divide-border border-y border-border">
          {TRIGGERS.map((def) => {
            const row = findTrigger(rows, def.kind);
            const status = triggerStatus(row, latestTrigger(rows, def.kind));
            const pending = change.isPending && change.variables?.def.kind === def.kind;
            const person = runsAs(row, me);
            return (
              <li key={def.kind} className="flex flex-wrap items-start justify-between gap-4 py-4">
                <div className="flex min-w-0 flex-col gap-1">
                  <p className="flex flex-wrap items-center gap-2 text-base font-medium text-text">
                    {def.title}
                    <Badge
                      tone={
                        status === "on"
                          ? "success"
                          : status === "limit_reached"
                            ? "danger"
                            : "neutral"
                      }
                    >
                      {STATUS_LABEL[status]}
                    </Badge>
                  </p>
                  <p className="text-sm text-text-2">{def.body}</p>
                  <p className="flex flex-wrap gap-x-4 gap-y-1 text-xs text-text-3">
                    {person ? <span>Acts as {person}</span> : null}
                    <span className="tabular-nums">
                      {runsToday(row)} of {dailyCap(row, def)} today
                    </span>
                    <span>Drafts wait for your approval</span>
                  </p>
                  {status === "limit_reached" ? (
                    <p className="text-sm text-text-2">
                      The last one reached its lifetime run limit and starts no new runs. Turning it
                      on sets up a new one.
                    </p>
                  ) : null}
                </div>
                {status === "on" ? (
                  <Button
                    variant="secondary"
                    disabled={pending}
                    aria-label={`Pause ${def.title}`}
                    onClick={() => change.mutate({ def, rows, to: "paused" })}
                  >
                    {pending ? "Pausing…" : "Pause"}
                  </Button>
                ) : (
                  <Button
                    variant="secondary"
                    disabled={pending}
                    aria-label={`Turn on ${def.title}`}
                    onClick={() => change.mutate({ def, rows, to: "on" })}
                  >
                    {pending ? "Turning on…" : "Turn on"}
                  </Button>
                )}
              </li>
            );
          })}
        </ul>
      )}
    </section>
  );
}
