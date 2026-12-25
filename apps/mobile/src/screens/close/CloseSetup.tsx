//! What a close needs around it: the checklist when there is none yet, the next
//! fiscal year, and reopening the period that was closed last.

import React, { useState } from "react";
import { View } from "react-native";
import { useQueryClient } from "@tanstack/react-query";
import type { FiscalPeriodRead } from "@finops/api-client";
import {
  Button,
  CardShell,
  Checkbox,
  ListRow,
  Notice,
} from "@finops/ui-native";

import { CommandSheet, ReasonAndDate } from "../../components/command-sheet";
import { useCan } from "../../lib/items";
import { workspaceKeys } from "../../lib/query";
import {
  STARTER_CHECKS,
  createChecklist,
  nextYearStart,
  openFiscalYear,
  reopenPeriod,
} from "../../lib/setup-commands";
import { shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { confirmFirst, useSalesCommand } from "../sales/parts";

function useRefreshClose() {
  const client = useQueryClient();
  const tenant = useActiveTenant();
  return () =>
    client.invalidateQueries({ queryKey: workspaceKeys.close(tenant) });
}

/** The first checklist: the starter checks, each one a choice. */
export function ChecklistSetup({
  bookId,
}: {
  bookId: string;
}): React.JSX.Element | null {
  const can = useCan();
  const refresh = useRefreshClose();
  const [chosen, setChosen] = useState<ReadonlySet<string>>(
    () => new Set(STARTER_CHECKS.map((check) => check.check_key)),
  );
  const save = useSalesCommand({
    prefix: "close-checklist",
    run: (key) => createChecklist(bookId, chosen, key),
    fallback: "The checklist was not saved.",
    success: "Close checklist saved",
    onDone: refresh,
  });
  if (!can("close.definition.create")) return null;
  const locked = save.pending || save.unknown;
  return (
    <CardShell icon="tasks" title="Month-end checklist">
      {STARTER_CHECKS.map((check) => (
        <Checkbox
          key={check.check_key}
          label={
            check.level === "HARD" ? `${check.label} (blocking)` : check.label
          }
          checked={chosen.has(check.check_key)}
          disabled={locked}
          onCheckedChange={(on) => {
            const next = new Set(chosen);
            if (on) next.add(check.check_key);
            else next.delete(check.check_key);
            setChosen(next);
          }}
        />
      ))}
      {save.error ? (
        <Notice tone={save.unknown ? "warning" : "danger"}>{save.error}</Notice>
      ) : null}
      <Button
        block
        loading={save.pending}
        disabled={save.pending || chosen.size === 0}
        onPress={save.start}
      >
        {save.unknown ? "Try again" : "Save checklist"}
      </Button>
    </CardShell>
  );
}

const CLOSED = new Set(["CLOSED", "LOCKED"]);

export function PeriodsCard({
  bookId,
  periods,
}: {
  bookId: string;
  periods: readonly FiscalPeriodRead[];
}): React.JSX.Element | null {
  const can = useCan();
  const refresh = useRefreshClose();
  const [reopening, setReopening] = useState(false);
  const [reason, setReason] = useState("");
  const [waiting, setWaiting] = useState(false);
  const last = periods
    .filter((period) => CLOSED.has(period.state))
    .sort((a, b) => b.start_date.localeCompare(a.start_date))[0];
  const start = nextYearStart(periods);

  const reopen = useSalesCommand({
    prefix: "period-reopen",
    run: (key) => reopenPeriod(bookId, last!.id, reason.trim(), key),
    fallback: "The period was not reopened.",
    onDone: ({ state }) => {
      setReopening(false);
      setWaiting(state === "waiting");
      return refresh();
    },
  });
  const year = useSalesCommand({
    prefix: "fiscal-year",
    run: (key) => openFiscalYear(bookId, start!, key),
    fallback: "The year was not opened.",
    success: "Fiscal year opened",
    onDone: refresh,
  });
  const canReopen = last !== undefined && can("close.period.request_reopen");
  const canOpen = start !== null && can("close.fiscal_year.open");
  if (!canReopen && !canOpen) return null;
  return (
    <CardShell icon="calendar" title="Periods">
      {last ? (
        <ListRow
          title={last.name}
          subtitle={`${shortDate(last.start_date)} to ${shortDate(last.end_date)}`}
          status={{
            label: last.state === "LOCKED" ? "Locked" : "Closed",
            tone: "neutral",
          }}
        />
      ) : null}
      {waiting ? (
        <Notice tone="info">
          Waiting for approval in the Inbox. Reopen it again once approved.
        </Notice>
      ) : null}
      {year.error ? (
        <Notice tone={year.unknown ? "warning" : "danger"}>{year.error}</Notice>
      ) : null}
      <View style={{ flexDirection: "row", flexWrap: "wrap", gap: 10 }}>
        {canReopen ? (
          <Button variant="secondary" onPress={() => setReopening(true)}>
            {`Reopen ${last.name}`}
          </Button>
        ) : null}
        {canOpen ? (
          <Button
            variant="secondary"
            loading={year.pending}
            disabled={year.pending}
            onPress={() =>
              year.unknown
                ? year.start()
                : confirmFirst(
                    `Open the fiscal year from ${shortDate(start)}?`,
                    "Open year",
                    year.start,
                  )
            }
          >
            Open next year
          </Button>
        ) : null}
      </View>
      {last ? (
        <CommandSheet
          open={reopening}
          title={`Reopen ${last.name}`}
          confirm="Reopen"
          ready={reason.trim() !== ""}
          command={reopen}
          onClose={() => setReopening(false)}
        >
          {(locked) => (
            <ReasonAndDate
              reason={reason}
              onReason={setReason}
              locked={locked}
            />
          )}
        </CommandSheet>
      ) : null}
    </CardShell>
  );
}
