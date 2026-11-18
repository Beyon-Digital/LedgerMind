/** Display helpers for timestamps and enum labels. */

const dateFormat = new Intl.DateTimeFormat("en-GB", {
  day: "numeric",
  month: "short",
  year: "numeric",
});
const dateTimeFormat = new Intl.DateTimeFormat("en-GB", {
  day: "numeric",
  month: "short",
  year: "numeric",
  hour: "2-digit",
  minute: "2-digit",
  timeZone: "UTC",
  timeZoneName: "short",
});

export function formatDate(iso: string | null | undefined): string {
  if (!iso) return "None";
  const date = new Date(iso);
  return Number.isNaN(date.getTime()) ? iso : dateFormat.format(date);
}

export function formatDateTime(iso: string | null | undefined): string {
  if (!iso) return "None";
  const date = new Date(iso);
  return Number.isNaN(date.getTime()) ? iso : dateTimeFormat.format(date);
}

/** "PAST_DUE" becomes "Past due". Sentence case, never all caps. */
export function sentenceCase(value: string): string {
  const spaced = value.replace(/[_-]+/g, " ").toLowerCase();
  return spaced.charAt(0).toUpperCase() + spaced.slice(1);
}

export function formatCount(value: number): string {
  return value.toLocaleString("en-US");
}

export function intervalLabel(interval: string): string {
  return interval === "MONTH" ? "month" : interval === "YEAR" ? "year" : interval.toLowerCase();
}
