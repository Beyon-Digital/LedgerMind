//! "Automatic AI tasks": the triggers, each with its state in
//! words, who it acts as, today's count against its cap, and one button to turn
//! it on or pause it. GST returns ask for their settings first. Whatever a trigger drafts waits for a person's approval.

import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Pause, Play, Settings } from "@finops/ui/icons";

import type { IconName } from "@finops/icons";
import {
  Badge,
  Button,
  IconChip,
  InlineError,
  SectionTitle,
  Skeleton,
} from "@finops/ui/primitives";

import { sessionUserId } from "../../lib/auth-session";
import { listAutomations, type AutomationRead } from "../../lib/finance";
import { stale, workspaceKeys } from "../../lib/query";
import {
  STATUS_LABEL,
  TRIGGERS,
  GST_RETURNS,
  TriggerError,
  dailyCap,
  findTrigger,
  latestTrigger,
  pauseTrigger,
  runsAs,
  runsToday,
  triggerStatus,
  turnOnTrigger,
  turnOnWith,
  type TriggerDef,
  type TriggerFailure,
  type TriggerKind,
} from "../../lib/triggers";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import { useOpener } from "../../lib/opener";
import { useIndia } from "../india/useIndia";
import { ReturnSettingsDialog } from "./ReturnSettingsDialog";

const PROBLEM: Record<TriggerFailure, string> = {
  forbidden: "You don’t have permission to change this. Ask a workspace owner for access.",
  changed:
    "This changed while you were looking, so nothing was applied. The list is up to date; try again.",
  failed: "Could not change this. Nothing was applied, so you can try again.",
  left_off: "The new settings weren’t saved, and this is now off. Turn it on again.",
};

const TRIGGER_ICONS: Record<TriggerKind, IconName> = {
  DOCUMENT_REGISTERED: "upload",
  BANK_IMPORT_COMMITTED: "bank",
  DAILY_SWEEP: "calendar",
  TAX_RETURN_PREP: "tax",
};

type Change = {
  def: TriggerDef;
  rows: readonly AutomationRead[];
  to: "on" | "paused" | "saved";
};
const DONE: Record<Change["to"], string> = {
  on: "turned on",
  paused: "paused",
  saved: "settings saved",
};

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
  const india = useIndia();
  const opener = useOpener();
  const [setting, setSetting] = useState(false);
  const me = sessionUserId();

  const refetch = () =>
    queryClient.fetchQuery({
      queryKey,
      queryFn: ({ signal }) => listAutomations({ signal }),
      staleTime: 0,
    });

  const change = useMutation({
    mutationFn: ({ def, rows, to }: Change) =>
      to === "paused"
        ? pauseTrigger(def.kind, rows, refetch)
        : def.reminder_days
          ? turnOnWith(def, rows, refetch)
          : turnOnTrigger(def, rows, refetch),
    onSuccess: (_row, { def, to }) => {
      setProblem("");
      setAnnounce(`${def.title} ${DONE[to]}`);
    },
    onError: (error) => {
      setAnnounce("");
      setProblem(PROBLEM[error instanceof TriggerError ? error.kind : "failed"]);
    },
    // Always read again: on success the row moved, on a conflict the list shows
    // what changed.
    onSettled: () => {
      setSetting(false);
      return queryClient.invalidateQueries({ queryKey });
    },
  });

  const rows = automations.data ?? [];
  const shown =
    india.gst || latestTrigger(rows, GST_RETURNS.kind) ? [...TRIGGERS, GST_RETURNS] : TRIGGERS;
  const openSettings = () => {
    opener.remember();
    setSetting(true);
  };

  return (
    <section aria-labelledby="triggers-heading" className="flex flex-col gap-4">
      <SectionTitle id="triggers-heading" icon="automation">
        Automatic AI tasks
      </SectionTitle>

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
          {shown.map((def) => {
            const row = findTrigger(rows, def.kind);
            const status = triggerStatus(row, latestTrigger(rows, def.kind));
            const pending = change.isPending && change.variables?.def.kind === def.kind;
            const person = runsAs(row, me);
            return (
              <li key={def.kind} className="flex flex-wrap items-start gap-3 py-4">
                <IconChip
                  icon={TRIGGER_ICONS[def.kind]}
                  tone={status === "on" ? "accent" : "muted"}
                />
                <div className="flex min-w-0 grow basis-1/2 flex-col gap-1">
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
                  <p className="flex flex-wrap gap-x-4 gap-y-1 text-xs text-text-3">
                    {person ? <span>Acts as {person}</span> : null}
                    {runsToday(row) > 0 ? (
                      <span className="tabular-nums">
                        {runsToday(row)} of {dailyCap(row, def)} today
                      </span>
                    ) : null}
                  </p>
                  {status === "limit_reached" ? (
                    <p className="text-sm text-text-2">Run limit reached. Turn on to restart.</p>
                  ) : null}
                </div>
                {status === "on" && def.reminder_days ? (
                  <Button
                    variant="ghost"
                    disabled={pending}
                    aria-label={`Settings for ${def.title}`}
                    onClick={openSettings}
                  >
                    <Settings aria-hidden="true" />
                    Settings
                  </Button>
                ) : null}
                {status === "on" ? (
                  <Button
                    variant="secondary"
                    disabled={pending}
                    aria-label={`Pause ${def.title}`}
                    onClick={() => change.mutate({ def, rows, to: "paused" })}
                  >
                    <Pause aria-hidden="true" />
                    {pending ? "Pausing…" : "Pause"}
                  </Button>
                ) : (
                  <Button
                    variant="secondary"
                    disabled={pending}
                    aria-label={`Turn on ${def.title}`}
                    onClick={() =>
                      def.reminder_days ? openSettings() : change.mutate({ def, rows, to: "on" })
                    }
                  >
                    <Play aria-hidden="true" />
                    {pending ? "Turning on…" : "Turn on"}
                  </Button>
                )}
              </li>
            );
          })}
        </ul>
      )}
      {setting ? (
        <ReturnSettingsDialog
          row={findTrigger(rows, GST_RETURNS.kind)}
          pending={change.isPending}
          onClose={() => setSetting(false)}
          onCloseFocus={opener.restore}
          onSave={(settings) =>
            change.mutate({
              def: { ...GST_RETURNS, ...settings },
              rows,
              to: findTrigger(rows, GST_RETURNS.kind)?.state === "ACTIVE" ? "saved" : "on",
            })
          }
        />
      ) : null}
    </section>
  );
}
