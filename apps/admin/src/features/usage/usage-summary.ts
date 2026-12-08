/**
 * Usage rows folded into what the charts draw. Every sum is a BigInt (credits as
 * micro-credits), so no figure on screen passes through a float. Floats are used only for
 * the length of a mark.
 */
import { formatCredits, toMicro } from "@/lib/credits";
import { formatCount } from "@/lib/format";
import type { AiUsageRow } from "@/lib/types";

export type Metric = "credits" | "runs" | "tokens";

export interface Sums {
  runs: number;
  prompt_tokens: number;
  completion_tokens: number;
  /** Micro-credits. */
  credits: bigint;
}

export interface Period extends Sums {
  /** First day of the period, `YYYY-MM-DD`. */
  day: string;
}

export interface ModelSums extends Sums {
  model_id: string | null;
}

/** Longer ranges are drawn a week per bar, so the bars stay wide enough to tap. */
export const WEEKLY_AFTER_DAYS = 92;
const MAX_DAYS = 3660;
const DAY_MS = 86_400_000;

const empty = (): Sums => ({ runs: 0, prompt_tokens: 0, completion_tokens: 0, credits: 0n });

function add(into: Sums, row: AiUsageRow): void {
  into.runs += row.runs;
  into.prompt_tokens += row.prompt_tokens;
  into.completion_tokens += row.completion_tokens;
  into.credits += toMicro(row.credits) ?? 0n;
}

/** One period per day (or week) from `from` to `to`, including the quiet ones. */
export function periods(
  rows: readonly AiUsageRow[],
  from: string,
  to: string,
): { unit: "day" | "week"; items: Period[] } {
  const start = Date.parse(`${from}T00:00:00Z`);
  const end = Date.parse(`${to}T00:00:00Z`);
  if (Number.isNaN(start) || Number.isNaN(end) || end < start) return { unit: "day", items: [] };
  const days = Math.min(MAX_DAYS, Math.round((end - start) / DAY_MS) + 1);
  const size = days > WEEKLY_AFTER_DAYS ? 7 : 1;
  const items: Period[] = Array.from({ length: Math.ceil(days / size) }, (_, index) => ({
    day: new Date(start + index * size * DAY_MS).toISOString().slice(0, 10),
    ...empty(),
  }));
  for (const row of rows) {
    const offset = Math.round((Date.parse(`${row.day}T00:00:00Z`) - start) / DAY_MS);
    const period = offset >= 0 ? items[Math.floor(offset / size)] : undefined;
    if (period) add(period, row);
  }
  return { unit: size === 7 ? "week" : "day", items };
}

export function valueOf(sums: Sums, metric: Metric): bigint {
  if (metric === "credits") return sums.credits;
  if (metric === "runs") return BigInt(Math.round(sums.runs));
  return BigInt(Math.round(sums.prompt_tokens + sums.completion_tokens));
}

/** Models, largest first for the chosen measure. */
export function byModel(rows: readonly AiUsageRow[], metric: Metric): ModelSums[] {
  const found = new Map<string | null, ModelSums>();
  for (const row of rows) {
    let entry = found.get(row.model_id);
    if (!entry) {
      entry = { model_id: row.model_id, ...empty() };
      found.set(row.model_id, entry);
    }
    add(entry, row);
  }
  return [...found.values()].sort((a, b) => {
    const left = valueOf(a, metric);
    const right = valueOf(b, metric);
    if (left !== right) return left > right ? -1 : 1;
    return (a.model_id ?? "").localeCompare(b.model_id ?? "");
  });
}

/** `value / whole` as 0..1, for the length of a mark. */
export function ratio(value: bigint, whole: bigint): number {
  if (whole <= 0n || value <= 0n) return 0;
  return Math.min(1, Number((value * 10_000n) / whole) / 10_000);
}

export function percent(value: bigint, whole: bigint): string {
  const share = ratio(value, whole);
  if (share === 0) return value > 0n ? "<1%" : "0%";
  return share < 0.01 ? "<1%" : `${Math.round(share * 100)}%`;
}

export function formatValue(value: bigint, metric: Metric): string {
  return metric === "credits" ? formatCredits(value) : formatCount(Number(value));
}
