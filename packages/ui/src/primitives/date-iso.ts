/**
 * Calendar dates as ISO `YYYY-MM-DD` strings, for `DatePicker`.
 *
 * A calendar date has no time and no zone. Everything here works on the year,
 * month and day numbers themselves, and the only `Date` objects are built with
 * `Date.UTC` and read or formatted in UTC, so a date can never slide to the day
 * before or after in the viewer's time zone. Years run from 1000 to 9999 and the
 * calendar is always Gregorian with Latin digits, whatever the locale, so the
 * text shown can always be typed back.
 */

export interface DateParts {
  year: number;
  /** 1 to 12. */
  month: number;
  day: number;
}

const ISO_DATE = /^(\d{4})-(\d{2})-(\d{2})$/;
const MIN_YEAR = 1000;
const MAX_YEAR = 9999;

export function daysInMonth(year: number, month: number): number {
  return new Date(Date.UTC(year, month, 0)).getUTCDate();
}

function isRealDate(year: number, month: number, day: number): boolean {
  return (
    Number.isInteger(year) &&
    Number.isInteger(month) &&
    Number.isInteger(day) &&
    year >= MIN_YEAR &&
    year <= MAX_YEAR &&
    month >= 1 &&
    month <= 12 &&
    day >= 1 &&
    day <= daysInMonth(year, month)
  );
}

/** The parts of a strict `YYYY-MM-DD` string that names a real day, else `null`. */
export function parseIsoDate(value: string | null | undefined): DateParts | null {
  if (typeof value !== "string") return null;
  const match = ISO_DATE.exec(value);
  if (!match) return null;
  const year = Number(match[1]);
  const month = Number(match[2]);
  const day = Number(match[3]);
  return isRealDate(year, month, day) ? { year, month, day } : null;
}

export function toIsoDate({ year, month, day }: DateParts): string {
  return `${String(year).padStart(4, "0")}-${String(month).padStart(2, "0")}-${String(day).padStart(2, "0")}`;
}

function fromUtc(date: Date): DateParts {
  return { year: date.getUTCFullYear(), month: date.getUTCMonth() + 1, day: date.getUTCDate() };
}

function toUtc({ year, month, day }: DateParts): Date {
  return new Date(Date.UTC(year, month - 1, day));
}

/** `iso` moved by whole days. A move that would leave the supported years is not made. */
export function addDays(iso: string, amount: number): string {
  const parts = parseIsoDate(iso);
  if (!parts) return iso;
  const moved = fromUtc(new Date(Date.UTC(parts.year, parts.month - 1, parts.day + amount)));
  return isRealDate(moved.year, moved.month, moved.day) ? toIsoDate(moved) : iso;
}

/** `iso` moved by whole months, keeping the day where the month has it (31 January + 1 = 28 or 29 February). */
export function addMonths(iso: string, amount: number): string {
  const parts = parseIsoDate(iso);
  if (!parts) return iso;
  const index = parts.year * 12 + (parts.month - 1) + amount;
  const year = Math.floor(index / 12);
  const month = index - year * 12 + 1;
  if (year < MIN_YEAR || year > MAX_YEAR) return iso;
  return toIsoDate({ year, month, day: Math.min(parts.day, daysInMonth(year, month)) });
}

/** 0 Sunday to 6 Saturday. */
export function weekdayOf(iso: string): number {
  const parts = parseIsoDate(iso);
  return parts ? toUtc(parts).getUTCDay() : 0;
}

/** `iso` held inside `min` and `max` (either may be absent). ISO dates order as text. */
export function clampIsoDate(iso: string, min: string | null, max: string | null): string {
  if (min && iso < min) return min;
  if (max && iso > max) return max;
  return iso;
}

/** Today's date where the viewer is: the one place the local zone is the right one. */
export function todayIsoDate(now: Date = new Date()): string {
  return toIsoDate({ year: now.getFullYear(), month: now.getMonth() + 1, day: now.getDate() });
}

type DateField = "day" | "month" | "year";

interface DateLayout {
  order: readonly DateField[];
  separator: string;
}

const base = { timeZone: "UTC", calendar: "gregory", numberingSystem: "latn" } as const;
const layouts = new Map<string, DateLayout>();
const formatters = new Map<string, Intl.DateTimeFormat>();

function formatter(
  kind: string,
  locale: string | undefined,
  options: Intl.DateTimeFormatOptions,
): Intl.DateTimeFormat {
  const key = `${kind}|${locale ?? ""}`;
  let found = formatters.get(key);
  if (!found) {
    try {
      found = new Intl.DateTimeFormat(locale, { ...base, ...options });
    } catch {
      // An unknown locale tag falls back to the runtime's own.
      found = new Intl.DateTimeFormat(undefined, { ...base, ...options });
    }
    formatters.set(key, found);
  }
  return found;
}

/** The order the locale writes day, month and year in, and what it puts between them. */
function layoutFor(locale: string | undefined): DateLayout {
  const key = locale ?? "";
  const cached = layouts.get(key);
  if (cached) return cached;
  const parts = formatter("numeric", locale, {
    day: "2-digit",
    month: "2-digit",
    year: "numeric",
  }).formatToParts(new Date(Date.UTC(2006, 0, 23)));
  const order = parts
    .map((part) => part.type)
    .filter((type): type is DateField => type === "day" || type === "month" || type === "year");
  const literal = parts.find((part) => part.type === "literal")?.value.trim() ?? "";
  const layout: DateLayout = {
    order: order.length === 3 ? order : ["year", "month", "day"],
    separator: literal === "/" || literal === "." || literal === "-" ? literal : "/",
  };
  layouts.set(key, layout);
  return layout;
}

/** The date as the locale writes it in figures, for example `25/12/2026` (en-IN) or `25.12.2026` (de-DE). */
export function formatDisplayDate(iso: string, locale?: string): string {
  const parts = parseIsoDate(iso);
  if (!parts) return "";
  const { order, separator } = layoutFor(locale);
  const text = {
    day: String(parts.day).padStart(2, "0"),
    month: String(parts.month).padStart(2, "0"),
    year: String(parts.year).padStart(4, "0"),
  };
  return order.map((field) => text[field]).join(separator);
}

/** The shape of `formatDisplayDate` as a hint, for example `DD/MM/YYYY`. */
export function datePattern(locale?: string): string {
  const { order, separator } = layoutFor(locale);
  const text = { day: "DD", month: "MM", year: "YYYY" };
  return order.map((field) => text[field]).join(separator);
}

function fullYear(digits: string): number | null {
  if (digits.length === 4) return Number(digits);
  // A two-digit year is this century's: 26 is 2026.
  if (digits.length === 2) return 2000 + Number(digits);
  return null;
}

/**
 * Read a typed date. Accepted: ISO (`2026-12-25`) in any locale; the locale's
 * own order with `/`, `.`, `-` or spaces between (`25/12/2026`, `25.12.26`); a
 * year-first date (`2026/12/25`); and the locale's order with no separators
 * (`25122026`, `251226`). Returns ISO, or `null` when the text is not a real day.
 */
export function parseTypedDate(text: string, locale?: string): string | null {
  const trimmed = text.trim();
  if (trimmed === "" || !/^[\d\s./-]+$/.test(trimmed)) return null;
  const groups = trimmed.match(/\d+/g) ?? [];
  const { order } = layoutFor(locale);
  let fields: Record<DateField, string> | null = null;
  if (groups.length === 3) {
    const [first, second, third] = groups as [string, string, string];
    if (first.length === 4) {
      fields = { year: first, month: second, day: third };
    } else {
      fields = { [order[0]!]: first, [order[1]!]: second, [order[2]!]: third } as Record<
        DateField,
        string
      >;
    }
  } else if (groups.length === 1 && (groups[0]!.length === 8 || groups[0]!.length === 6)) {
    const digits = groups[0]!;
    const yearWidth = digits.length === 8 ? 4 : 2;
    let at = 0;
    const taken: Partial<Record<DateField, string>> = {};
    for (const field of order) {
      const width = field === "year" ? yearWidth : 2;
      taken[field] = digits.slice(at, at + width);
      at += width;
    }
    fields = taken as Record<DateField, string>;
  }
  if (!fields) return null;
  if (fields.day.length > 2 || fields.month.length > 2) return null;
  const year = fullYear(fields.year);
  if (year === null) return null;
  const month = Number(fields.month);
  const day = Number(fields.day);
  return isRealDate(year, month, day) ? toIsoDate({ year, month, day }) : null;
}

/** The month and year above the grid, for example "December 2026". */
export function monthCaption(year: number, month: number, locale?: string): string {
  return formatter("caption", locale, { month: "long", year: "numeric" }).format(
    new Date(Date.UTC(year, month - 1, 1)),
  );
}

/** A day's full name for assistive tech, for example "Friday, 25 December 2026". */
export function fullDateLabel(iso: string, locale?: string): string {
  const parts = parseIsoDate(iso);
  if (!parts) return "";
  return formatter("full", locale, {
    weekday: "long",
    day: "numeric",
    month: "long",
    year: "numeric",
  }).format(toUtc(parts));
}

/** The seven weekday names in column order, short for the heading and long for its name. */
export function weekdayNames(
  locale: string | undefined,
  firstDay: number,
): { short: string; long: string }[] {
  const short = formatter("weekday-short", locale, { weekday: "short" });
  const long = formatter("weekday-long", locale, { weekday: "long" });
  return Array.from({ length: 7 }, (_, column) => {
    // 4 January 1970 was a Sunday.
    const date = new Date(Date.UTC(1970, 0, 4 + ((firstDay + column) % 7)));
    return { short: short.format(date), long: long.format(date) };
  });
}

interface WeekInfo {
  firstDay: number;
}

/** The weekday the locale's week starts on, 0 Sunday to 6 Saturday. Monday when the runtime cannot say. */
export function firstDayOfWeek(locale?: string): number {
  try {
    const tag = locale ?? new Intl.DateTimeFormat().resolvedOptions().locale;
    const info = new Intl.Locale(tag) as Intl.Locale & {
      getWeekInfo?: () => WeekInfo;
      weekInfo?: WeekInfo;
    };
    const week = info.getWeekInfo?.() ?? info.weekInfo;
    if (week && Number.isInteger(week.firstDay)) return week.firstDay % 7;
  } catch {
    // Fall through to Monday.
  }
  return 1;
}

/**
 * The weeks of a month as rows of seven ISO dates, with `null` where a cell
 * belongs to the month before or after. Always six rows, so the grid keeps its
 * height from month to month.
 */
export function monthGrid(year: number, month: number, firstDay: number): (string | null)[][] {
  const lead = (weekdayOf(toIsoDate({ year, month, day: 1 })) - firstDay + 7) % 7;
  const count = daysInMonth(year, month);
  return Array.from({ length: 6 }, (_, row) =>
    Array.from({ length: 7 }, (_, column) => {
      const day = row * 7 + column - lead + 1;
      return day >= 1 && day <= count ? toIsoDate({ year, month, day }) : null;
    }),
  );
}
