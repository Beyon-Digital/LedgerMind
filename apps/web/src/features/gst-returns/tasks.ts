//! The rows GST returns put in Tasks: a return prepared and ready to check, one
//! falling due, one overdue. Needs you says only "Ready", "Due" or "Overdue" of
//! them, so the return is read from the work item behind the row and named here.

import { useQuery } from "@tanstack/react-query";
import {
  financeV2,
  taxV2Api,
  unwrapV2Read,
  type GstReturnRef,
  type NeedItem,
} from "@finops/api-client";

import { stale, workspaceKeys } from "../../lib/query";
import { useActiveTenant } from "../../lib/ui-hooks";
import type { WorkItemRow } from "../../lib/workbench";
import { FORM_WORDS, periodWords, returnHref } from "./api";

const TYPES = ["tax.return.ready", "tax.return.due", "tax.return.overdue"] as const;
type TaskType = (typeof TYPES)[number];

/** What the server puts on the item. Never a GSTIN and never an amount. */
interface ReturnTask extends GstReturnRef {
  type: TaskType;
  due_date: string;
  blocking: number;
  warnings: number;
}

function read(row: WorkItemRow): ReturnTask | null {
  const type = TYPES.find((one) => one === row.item_type);
  const about = row.safe_parameters;
  if (!type || typeof about !== "object" || about === null || Array.isArray(about)) return null;
  const { registration_id, form, period_start, period_months, due_date } = about;
  if (
    typeof registration_id !== "string" ||
    (form !== "GSTR1" && form !== "GSTR3B") ||
    typeof period_start !== "string" ||
    !/^\d{4}-(0[1-9]|1[0-2])$/.test(period_start) ||
    (period_months !== 1 && period_months !== 3) ||
    typeof due_date !== "string"
  )
    return null;
  const count = (value: unknown) => (typeof value === "number" ? value : 0);
  return {
    type,
    registration_id,
    form,
    period_start,
    period_months,
    due_date,
    blocking: count(about.blocking),
    warnings: count(about.warnings),
  };
}

/** Today in India, where returns fall due. */
export const indiaToday = (now: Date = new Date()): string =>
  new Date(now.getTime() + 330 * 60_000).toISOString().slice(0, 10);

const daysBetween = (from: string, to: string): number =>
  Math.round((Date.parse(`${to}T00:00:00Z`) - Date.parse(`${from}T00:00:00Z`)) / 86_400_000);

function dueWords(due: string, today: string): string {
  const left = daysBetween(today, due);
  if (left < 0) return "is overdue";
  if (left === 0) return "is due today";
  return left === 1 ? "is due tomorrow" : `is due in ${left} days`;
}

/** The row with its return named. `gstin` tells several registrations apart. */
export function returnNeed(
  item: NeedItem,
  row: WorkItemRow,
  gstin: string | null,
  today: string,
): NeedItem {
  const task = read(row);
  if (!task) return item;
  const name = `${FORM_WORDS[task.form]} for ${periodWords(task)}`;
  const ready = task.type === "tax.return.ready";
  const attention = task.blocking + task.warnings;
  const detail = [
    ready && attention > 0 ? `${attention} ${attention === 1 ? "needs" : "need"} attention` : null,
    ready ? `Return ${dueWords(task.due_date, today)}` : null,
    gstin,
  ].filter(Boolean);
  return {
    ...item,
    title: ready ? `${name} is ready to check` : `${name} ${dueWords(task.due_date, today)}`,
    detail: detail.join(" · ") || null,
    waiting_reason: {
      ...item.waiting_reason,
      words: ready
        ? "It was prepared automatically. A person checks it and files it."
        : "It is not marked as filed.",
    },
    // The row does not lapse on the due date: the return is then overdue.
    expires_at: null,
    open: { href_kind: "tax_return", id: returnHref(task) },
  };
}

const isOurs = (item: NeedItem) =>
  item.kind === "work_item" && /^(ready|due|overdue)$/i.test(item.title);

/** `items`, with every GST return row named. Reads nothing when there is none,
 * and leaves a row as it was while its return is not known. */
export function useReturnNeeds(items: NeedItem[]): NeedItem[] {
  const tenant = useActiveTenant();
  const wanted = items.filter(isOurs).map((item) => item.id);
  const enabled = wanted.length > 0;
  const rows = useQuery({
    queryKey: [...workspaceKeys.needsYou(tenant), "returns", wanted.join()],
    staleTime: stale.feed,
    enabled,
    queryFn: async ({ signal }) =>
      unwrapV2Read<{ items?: WorkItemRow[] }>(
        await financeV2.reads.readWorkflowListWorkItems(
          { queue: "review", limit: 200 },
          { signal },
        ),
      ).items ?? [],
  });
  const registrations = useQuery({
    queryKey: workspaceKeys.taxRegistrations(tenant),
    staleTime: stale.tax,
    enabled,
    queryFn: ({ signal }) => taxV2Api.registrations({ include_inactive: true }, { signal }),
  });
  if (!enabled) return items;
  const byId = new Map((rows.data ?? []).map((row) => [row.work_item_id, row]));
  const gstins = (registrations.data?.registrations ?? []).filter((r) => r.pack_id === "in-gst");
  const today = indiaToday();
  return items.map((item) => {
    const row = isOurs(item) ? byId.get(item.id) : undefined;
    if (!row) return item;
    const about = row.safe_parameters as { registration_id?: unknown } | null;
    const own = gstins.find((one) => one.id === about?.registration_id);
    return returnNeed(
      item,
      row,
      gstins.length > 1 ? (own?.registration_number ?? null) : null,
      today,
    );
  });
}
