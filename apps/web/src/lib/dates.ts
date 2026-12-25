//! Dates as people read them. Every date the app shows is written here, in the
//! person's own locale. Money is not: it has its own exact rendering.

const CALENDAR_DATE = /^\d{4}-\d{2}-\d{2}$/;

let shownIn: string | undefined;

/** The locale dates are shown in. Unset, it is the browser's own. */
export function setDateLocale(locale: string | undefined): void {
  shownIn = locale;
}

/**
 * A wire date or timestamp in words, or null when there is none to show.
 *
 * A calendar date (`YYYY-MM-DD`) has no time zone. It is read and shown in UTC,
 * so an invoice or due date never moves to the day before or after. A moment is
 * shown on the viewer's own clock.
 */
export function formatDate(
  value: string | Date | null | undefined,
  options: Intl.DateTimeFormatOptions,
  locale: string | undefined = shownIn,
): string | null {
  if (!value) return null;
  const calendar = typeof value === "string" && CALENDAR_DATE.test(value);
  const at = calendar ? new Date(`${value}T00:00:00Z`) : new Date(value);
  if (Number.isNaN(at.getTime())) return null;
  return new Intl.DateTimeFormat(
    locale,
    calendar ? { ...options, timeZone: "UTC" } : options,
  ).format(at);
}
