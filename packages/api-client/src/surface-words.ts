//! The words under a row of the AI-first surface, shared by web and native:
//! when something happened, an amount in its currency, what a suggestion would
//! post, and what a refused decision says. Pure. Money is a string end to end:
//! it is written by `formatMoney` and never parsed to a number.

import { ApiError } from "./errors";
import { isMoneyString } from "./money";
import { formatMoney } from "./money-format";
import type { NeedItem } from "./needs-you";

const MINUTE = 60_000;
const HOUR = 60 * MINUTE;
const DAY = 24 * HOUR;

/** English relative time in the style of `Intl.RelativeTimeFormat` with
 * `numeric: "auto"`, written out so it reads the same on every runtime: Hermes
 * does not ship that formatter. `count` is never zero here. */
function relative(count: number, unit: "minute" | "hour" | "day"): string {
  if (unit === "day" && count === -1) return "yesterday";
  if (unit === "day" && count === 1) return "tomorrow";
  const n = Math.abs(count);
  const words = `${n} ${unit}${n === 1 ? "" : "s"}`;
  return count < 0 ? `${words} ago` : `in ${words}`;
}

/** "3 days ago", "tomorrow", "in 2 hours". Falls back to nothing when the
 * timestamp is not a date. */
export function relativeWords(
  iso: string | null | undefined,
  now: number = Date.now(),
): string | null {
  if (!iso) return null;
  const at = new Date(iso).getTime();
  if (Number.isNaN(at)) return null;
  const diff = at - now;
  const abs = Math.abs(diff);
  if (abs < MINUTE) return "just now";
  if (abs < HOUR) return relative(Math.round(diff / MINUTE), "minute");
  if (abs < DAY) return relative(Math.round(diff / HOUR), "hour");
  if (abs < 30 * DAY) return relative(Math.round(diff / DAY), "day");
  return new Date(at).toLocaleDateString("en", {
    month: "short",
    day: "numeric",
    year: "numeric",
  });
}

/** What an amount that is not a decimal string shows instead of its text. */
const MONEY_PLACEHOLDER = "—";

/** An amount off the wire, in its currency. The code comes from the record or
 * the workspace preferences; until it is known the grouped amount is shown
 * alone. Text that is not an amount shows a dash, never a guess. */
export function formatAmount(
  amount: string | null | undefined,
  currency: string | null | undefined,
): string {
  const text = (amount ?? "").trim();
  if (isMoneyString(text)) return formatMoney(text, currency);
  return currency ? `${currency} ${MONEY_PLACEHOLDER}` : MONEY_PLACEHOLDER;
}

/** The words under a Needs-you row's title: when it was asked and when it
 * lapses. */
export function needWhen(
  item: Pick<NeedItem, "created_at" | "expires_at">,
  now: number = Date.now(),
): string | null {
  const asked = relativeWords(item.created_at, now);
  const left = relativeWords(item.expires_at, now);
  const lapses = left
    ? new Date(item.expires_at as string).getTime() < now
      ? `Expired ${left}`
      : `Expires ${left}`
    : null;
  const parts = [asked ? `Asked ${asked}` : null, lapses].filter(Boolean);
  return parts.length > 0 ? parts.join(" · ") : null;
}

export interface DescribedField {
  label: string;
  /** One line, or several lines (for example the lines of a journal entry). */
  value: string | string[];
}

function humanize(key: string): string {
  const words = key
    .replace(/([a-z])([A-Z])/g, "$1 $2")
    .replace(/[_-]+/g, " ")
    .trim()
    .toLowerCase();
  return words ? words.charAt(0).toUpperCase() + words.slice(1) : key;
}

const IDENTIFIER_KEY =
  /(^|_|-)(id|ids|uuid|version|nonce|digest)$|^aggregate|^expected_version$/i;
const MONEY_KEY = /amount|total|debit|credit|balance|price/i;
const MONEY_VALUE = /^-?\d+(\.\d+)?$/;

function scalar(
  key: string,
  value: unknown,
  currency: string | null,
): string | null {
  if (typeof value === "string") {
    const text = value.trim();
    if (!text) return null;
    return MONEY_KEY.test(key) && MONEY_VALUE.test(text)
      ? formatAmount(text, currency)
      : text;
  }
  if (typeof value === "number" || typeof value === "boolean")
    return String(value);
  return null;
}

/** The suggestion's own fields, for the confirmation: scalar values and the
 * lines of nested records, without identifiers. */
export function describePayload(
  payload: Record<string, unknown> | undefined,
  currency: string | null,
): DescribedField[] {
  const fields: DescribedField[] = [];
  for (const [key, value] of Object.entries(payload ?? {})) {
    if (IDENTIFIER_KEY.test(key)) continue;
    if (Array.isArray(value)) {
      const lines = value
        .map((item) => {
          if (item && typeof item === "object" && !Array.isArray(item)) {
            return Object.entries(item as Record<string, unknown>)
              .filter(([k]) => !IDENTIFIER_KEY.test(k))
              .map(([k, v]) => {
                const text = scalar(k, v, currency);
                return text
                  ? `${humanize(k).replace(/ amount$/i, "")} ${text}`
                  : null;
              })
              .filter((part): part is string => part !== null)
              .join(" · ");
          }
          return scalar(key, item, currency) ?? "";
        })
        .filter(Boolean);
      if (lines.length > 0) fields.push({ label: humanize(key), value: lines });
      continue;
    }
    const text = scalar(key, value, currency);
    if (text) fields.push({ label: humanize(key), value: text });
  }
  return fields;
}

export const PERMISSION_TEXT =
  "You don’t have permission to decide this. Ask a workspace owner to decide it or to change your access.";

/** A readable sentence for a failed decision. Denials are shown in words, not
 * as an error code. */
export function decisionErrorText(error: unknown): string {
  if (error instanceof ApiError) {
    if (error.kind === "forbidden") return PERMISSION_TEXT;
    if (error.kind === "unauthenticated")
      return "Your session has ended. Sign in again to continue.";
    if (error.kind === "network")
      return "You appear to be offline. Check your connection and try again.";
    return error.message || "That did not go through. Nothing was changed.";
  }
  const message = error instanceof Error ? error.message.trim() : "";
  if (!message) return "That did not go through. Nothing was changed.";
  if (
    /^forbidden$|^denied$|^unauthori[sz]ed$|^(capability|scope):|forbidden|not permitted|not allowed|missing[ _](capability|scope)|permission/i.test(
      message,
    )
  ) {
    return PERMISSION_TEXT;
  }
  return message;
}
