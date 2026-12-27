//! Report periods. Dates are plain `YYYY-MM-DD` strings end to end (the API's
//! shape); arithmetic uses calendar parts, never a timezone-dependent Date
//! round trip, so "this month" is the same day the person sees on the wall.

import { businessToday } from "@finops/api-client";

export type PeriodPreset =
  | "this-month"
  | "last-month"
  | "this-quarter"
  | "this-fiscal-year"
  | "custom";

export interface DateRange {
  /** First day, inclusive. */
  start: string;
  /** Last day, inclusive. */
  end: string;
}

export const PERIOD_PRESET_OPTIONS: ReadonlyArray<{ value: PeriodPreset; label: string }> = [
  { value: "this-month", label: "This month" },
  { value: "last-month", label: "Last month" },
  { value: "this-quarter", label: "This quarter" },
  { value: "this-fiscal-year", label: "This fiscal year" },
  { value: "custom", label: "Custom" },
];

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

const ISO_DATE = /^(\d{4})-(\d{2})-(\d{2})$/;

const pad = (n: number): string => String(n).padStart(2, "0");

function lastDayOfMonth(year: number, month: number): number {
  return new Date(Date.UTC(year, month, 0)).getUTCDate();
}

function iso(year: number, month: number, day: number): string {
  return `${String(year).padStart(4, "0")}-${pad(month)}-${pad(day)}`;
}

/** A real calendar date in `YYYY-MM-DD` form. */
export function isValidIsoDate(value: string): boolean {
  const match = ISO_DATE.exec(value);
  if (!match) return false;
  const [year, month, day] = [Number(match[1]), Number(match[2]), Number(match[3])];
  return month >= 1 && month <= 12 && day >= 1 && day <= lastDayOfMonth(year, month);
}

/** Today where the workspace is, as `YYYY-MM-DD`. */
export function todayIso(now: Date = new Date()): string {
  return businessToday(now);
}

/** `2026-04-01` becomes `1 Apr 2026`. Anything that is not a date is returned as is. */
export function formatDay(value: string): string {
  const match = ISO_DATE.exec(value);
  if (!match || !isValidIsoDate(value)) return value;
  return `${Number(match[3])} ${MONTHS[Number(match[2]) - 1]} ${match[1]}`;
}

/** A period that is one calendar month is `Apr 2026`; any other is its dates. */
export function formatMonth(start: string, end: string): string {
  const from = ISO_DATE.exec(start);
  if (!from || !isValidIsoDate(end)) return start;
  const [year, month] = [Number(from[1]), Number(from[2])];
  return start.endsWith("-01") && end === iso(year, month, lastDayOfMonth(year, month))
    ? `${MONTHS[month - 1]} ${year}`
    : describeRange({ start, end });
}

/** `1 Apr 2026 to 30 Nov 2026`. */
export function describeRange(range: DateRange): string {
  return `${formatDay(range.start)} to ${formatDay(range.end)}`;
}

function monthRange(year: number, month: number, months = 1): DateRange {
  const endIndex = month - 1 + (months - 1);
  const endYear = year + Math.floor(endIndex / 12);
  const endMonth = (endIndex % 12) + 1;
  return {
    start: iso(year, month, 1),
    end: iso(endYear, endMonth, lastDayOfMonth(endYear, endMonth)),
  };
}

/**
 * The inclusive range a preset covers on `today`. Periods run to their last
 * day: a month report covers the whole month, and days that have not happened
 * simply have nothing posted. The quarter follows the fiscal year, so a
 * workspace whose year starts in April sees April to June, then July to
 * September. `custom` has no range of its own.
 */
export function presetRange(
  preset: Exclude<PeriodPreset, "custom">,
  today: string,
  fiscalYearStartMonth: number,
): DateRange {
  const match = ISO_DATE.exec(today);
  const year = match ? Number(match[1]) : new Date().getFullYear();
  const month = match ? Number(match[2]) : new Date().getMonth() + 1;
  const fiscalStart =
    Number.isInteger(fiscalYearStartMonth) &&
    fiscalYearStartMonth >= 1 &&
    fiscalYearStartMonth <= 12
      ? fiscalYearStartMonth
      : 1;

  switch (preset) {
    case "this-month":
      return monthRange(year, month);
    case "last-month":
      return month === 1 ? monthRange(year - 1, 12) : monthRange(year, month - 1);
    case "this-quarter": {
      const offset = (month - fiscalStart + 12) % 12;
      const quarterOffset = offset - (offset % 3);
      const startMonth = ((fiscalStart - 1 + quarterOffset) % 12) + 1;
      const startYear = startMonth <= month ? year : year - 1;
      return monthRange(startYear, startMonth, 3);
    }
    case "this-fiscal-year": {
      const startYear = month >= fiscalStart ? year : year - 1;
      return monthRange(startYear, fiscalStart, 12);
    }
  }
}

/** Why a custom range cannot be run yet, or null when it can. */
export function rangeProblem(start: string, end: string): string | null {
  if (!isValidIsoDate(start) || !isValidIsoDate(end)) return "Enter a start and an end date.";
  if (start > end) return "The start date must be on or before the end date.";
  return null;
}
