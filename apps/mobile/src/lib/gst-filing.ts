//! GST returns on the phone, to look at only: when each is due, where it
//! stands, and the bills whose credit waits for the supplier. Preparing,
//! filing and paying stay on the web. Every amount is the server's text; none
//! is added up here.

import {
  formatAmount,
  gstReturnsApi,
  scaledMoney,
  type CallOptions,
  type GstCalendarReturn,
  type GstHeads,
  type GstReturnForm,
  type GstReturnStatus,
  type Gstr2bRow,
} from "@finops/api-client";
import type { BadgeTone } from "@finops/ui-native";

export const FORM_NAMES: Record<GstReturnForm, string> = {
  GSTR1: "GSTR-1",
  GSTR3B: "GSTR-3B",
};

export const STATUS_WORDS: Record<
  GstReturnStatus,
  { label: string; tone: BadgeTone }
> = {
  NOT_DUE: { label: "Not due yet", tone: "neutral" },
  DUE_SOON: { label: "Due soon", tone: "warning" },
  DUE_TODAY: { label: "Due today", tone: "warning" },
  OVERDUE: { label: "Overdue", tone: "danger" },
  PREPARED: { label: "Prepared", tone: "info" },
  FILED: { label: "Filed", tone: "success" },
  SETTLED: { label: "Filed and paid", tone: "success" },
};

const day = (iso: string, options: Intl.DateTimeFormatOptions) => {
  const date = new Date(`${iso.slice(0, 10)}T00:00:00Z`);
  return Number.isNaN(date.getTime())
    ? iso
    : date.toLocaleDateString(undefined, { ...options, timeZone: "UTC" });
};

/** "Nov 20, 2026": a last day can be a year away. */
export const fullDate = (iso: string): string =>
  day(iso, { month: "short", day: "numeric", year: "numeric" });

/** "Nov 2026", or "Oct to Dec 2026" for a quarter. */
export function periodName(period: {
  period_start: string;
  period_months: 1 | 3;
}): string {
  const [year = 0, month = 1] = period.period_start.split("-").map(Number);
  const at = (add: number) =>
    new Date(Date.UTC(year, month - 1 + add, 1)).toISOString();
  const last = day(at(period.period_months - 1), {
    month: "short",
    year: "numeric",
  });
  return period.period_months === 1
    ? last
    : `${day(at(0), { month: "short" })} to ${last}`;
}

export const isFiled = (item: GstCalendarReturn): boolean =>
  item.status === "FILED" || item.status === "SETTLED";

/** When, in words: the due day, or the day it was filed. */
export function whenWords(item: GstCalendarReturn): string {
  if (item.filing) return `Filed ${fullDate(item.filing.filed_on)}`;
  if (item.due_on) return `Due ${fullDate(item.due_on)}`;
  return item.reason === "composition_scheme"
    ? "Not filed under the composition scheme"
    : "No due date is known";
}

const counted = (n: number, one: string, many: string) =>
  n === 0 ? null : `${n} ${n === 1 ? one : many}`;

/** "2 to fix · 1 to check", or null when nothing was found. */
export function problemWords(counts: {
  blocking: number;
  warnings: number;
}): string | null {
  return (
    [
      counted(counts.blocking, "to fix", "to fix"),
      counted(counts.warnings, "to check", "to check"),
    ]
      .filter(Boolean)
      .join(" · ") || null
  );
}

/** What is still to be filed, the soonest first, then what was, the latest
 * first. A return without a day comes last. */
export function inOrder(returns: readonly GstCalendarReturn[]): {
  open: GstCalendarReturn[];
  filed: GstCalendarReturn[];
} {
  const due = (item: GstCalendarReturn) => item.due_on ?? "9999-12-31";
  const by = (a: GstCalendarReturn, b: GstCalendarReturn) =>
    due(a).localeCompare(due(b)) || a.form.localeCompare(b.form);
  return {
    open: returns.filter((item) => !isFiled(item)).sort(by),
    filed: returns.filter(isFiled).sort((a, b) => by(b, a)),
  };
}

const HEADS = [
  ["igst", "IGST"],
  ["cgst", "CGST"],
  ["sgst", "SGST"],
] as const;

/** "CGST ₹90.00 · SGST ₹90.00": the heads there are, never one sum. */
export function headWords(heads: GstHeads | undefined): string {
  const parts = HEADS.filter(
    ([head]) => heads && scaledMoney(heads[head]) !== 0n,
  ).map(([head, name]) => `${name} ${formatAmount(heads![head], "INR")}`);
  return parts.join(" · ") || formatAmount("0.0000", "INR");
}

const PAGE = 500;
/** More purchases than anyone reads on a phone. */
const PAGES = 10;

export interface WaitingBills {
  rows: Gstr2bRow[];
  /** All there are, though `rows` may stop short. */
  total: number;
}

/** Bills of returns already filed that no supplier statement lists yet. Asked
 * about this month, whose return looks back at all of them. */
export async function waitingBills(
  registrationId: string,
  month: string,
  options: CallOptions = {},
): Promise<WaitingBills> {
  const rows: Gstr2bRow[] = [];
  let total = 0;
  for (let page = 0; page < PAGES; page++) {
    const found = await gstReturnsApi.gstr2b(
      {
        registration_id: registrationId,
        period: month,
        offset: page * PAGE,
        limit: PAGE,
      },
      options,
    );
    total = found.counts.WAITING_FOR_SUPPLIER ?? 0;
    rows.push(
      ...found.rows.filter((row) => row.outcome === "WAITING_FOR_SUPPLIER"),
    );
    if (rows.length >= total || (page + 1) * PAGE >= found.row_count) break;
  }
  rows.sort((a, b) =>
    (a.claim_by ?? "9999").localeCompare(b.claim_by ?? "9999"),
  );
  return { rows, total };
}
