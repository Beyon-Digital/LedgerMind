//! The periods a report covers, by the web's rules (`features/reports/period`).
//! Days are plain `YYYY-MM-DD` text worked out from calendar parts, never
//! through a time zone.

export type PeriodPreset =
  | "this-month"
  | "last-month"
  | "this-quarter"
  | "this-fiscal-year"
  | "last-fiscal-year"
  | "custom";

/** Both days included. */
export interface DateRange {
  start: string;
  end: string;
}

export const PERIODS: readonly { value: PeriodPreset; label: string }[] = [
  { value: "this-month", label: "This month" },
  { value: "last-month", label: "Last month" },
  { value: "this-quarter", label: "This quarter" },
  { value: "this-fiscal-year", label: "This fiscal year" },
  { value: "last-fiscal-year", label: "Last fiscal year" },
  { value: "custom", label: "Other dates" },
];

const two = (n: number) => String(n).padStart(2, "0");

/** `count` whole months from month `index`, counted from January of year 0. */
function months(index: number, count: number): DateRange {
  const day = (at: number, d: number) =>
    `${String(Math.floor(at / 12)).padStart(4, "0")}-${two((at % 12) + 1)}-${two(d)}`;
  const last = index + count - 1;
  const lastDay = new Date(
    Date.UTC(Math.floor(last / 12), (last % 12) + 1, 0),
  ).getUTCDate();
  return { start: day(index, 1), end: day(last, lastDay) };
}

/** The range a preset covers on `today`. Quarters follow the fiscal year. */
export function presetRange(
  preset: Exclude<PeriodPreset, "custom">,
  today: string,
  fiscalStart: number | undefined,
): DateRange {
  const [year = 0, month = 1] = today.split("-").map(Number);
  const now = year * 12 + month - 1;
  const first =
    fiscalStart && fiscalStart >= 1 && fiscalStart <= 12 ? fiscalStart : 1;
  const since = (month - first + 12) % 12;
  switch (preset) {
    case "this-month":
      return months(now, 1);
    case "last-month":
      return months(now - 1, 1);
    case "this-quarter":
      return months(now - (since % 3), 3);
    case "this-fiscal-year":
      return months(now - since, 12);
    case "last-fiscal-year":
      return months(now - since - 12, 12);
  }
}
