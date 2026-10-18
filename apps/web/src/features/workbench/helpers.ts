//! Shared display helpers for the expert workbenches (UX v2.0.1). Wire
//! values never get client-side finance math — Monetary_Strings render
//! verbatim through `displayMoney`/`MoneyText`; timestamps get a compact
//! human form here only.

import { displayMoney } from "../../lib/finance";
import { isMoneyString } from "@finops/api-client";

export { displayMoney, INVALID_MONEY_MARKER } from "../../lib/finance";

/** Compact "Oct 5, 2026" date for wire timestamps/dates; "—" when absent. */
export function fmtDate(value: string | null | undefined): string {
  if (!value) return "—";
  const isDateOnly = /^\d{4}-\d{2}-\d{2}$/.test(value);
  const d = new Date(isDateOnly ? `${value}T00:00:00Z` : value);
  if (Number.isNaN(d.getTime())) return value;
  return d.toLocaleDateString("en-US", {
    month: "short",
    day: "numeric",
    year: "numeric",
    // Accounting dates are calendar values; converting midnight UTC to the
    // viewer's timezone must not move an invoice or due date into another day.
    ...(isDateOnly ? { timeZone: "UTC" } : {}),
  });
}

/** Compact "Oct 5 · 14:32" timestamp; "—" when absent. */
export function fmtDateTime(value: string | null | undefined): string {
  if (!value) return "—";
  const d = new Date(value);
  if (Number.isNaN(d.getTime())) return value;
  const date = d.toLocaleDateString("en-US", { month: "short", day: "numeric" });
  const time = d.toLocaleTimeString("en-US", { hour: "2-digit", minute: "2-digit", hour12: false });
  return `${date} · ${time}`;
}

/** Truncated UUID for dense tables — "4f9c2a1b" (first 8) is enough to
 * correlate an audit trail without a 36-char column. */
export function shortId(value: string | null | undefined): string {
  if (!value) return "—";
  return value.length > 10 ? value.slice(0, 8) : value;
}

/** snake_case/SCREAMING_SNAKE → Title Case for status columns. */
export function titleCase(value: string | null | undefined): string {
  if (!value) return "—";
  return value
    .replace(/_/g, " ")
    .toLowerCase()
    .replace(/\b\w/g, (c) => c.toUpperCase());
}

/** Status → Badge tone. Deliberately conservative: only positive/negative
 * terminal states get color; everything else stays neutral so semantic
 * colors keep meaning. */
export function statusTone(
  value: string | null | undefined,
): "success" | "danger" | "warning" | "neutral" | "accent" {
  const v = (value ?? "").toUpperCase();
  if (
    [
      "ACTIVE",
      "APPROVED",
      "RESOLVED",
      "COMMITTED",
      "COMPLETED",
      "POSTED",
      "ACTIVATED",
      "READY",
      "INCLUDED",
    ].includes(v)
  )
    return "success";
  if (["REJECTED", "FAILED", "CANCELLED", "EXPIRED", "BLOCKED", "STALE", "DENIED"].includes(v))
    return "danger";
  if (
    [
      "PENDING",
      "REQUESTED",
      "IN_PROGRESS",
      "OPEN",
      "SUSPENDED",
      "DRAFT",
      "REGISTERED",
      "PARTIAL",
      "ACKED",
    ].includes(v)
  )
    return "warning";
  return "neutral";
}

/** Money-ish wire value → display string (— when not a Monetary_String). */
export function money(value: unknown): string {
  return typeof value === "string" && isMoneyString(value.trim()) ? displayMoney(value) : "—";
}

/** First string field of a record, else the dash marker. */
export function pick(...values: (string | null | undefined)[]): string {
  for (const v of values) if (v) return v;
  return "—";
}

/** Principal/target/requester refs come over the wire as
 * `{id, kind, membership_id?}` objects (generated client types claim
 * `string` — codegen drift). Render a compact "USER · 11111111" label;
 * accept a bare string too so either wire shape works. */
export interface WireRef {
  id?: string | null;
  kind?: string | null;
  membership_id?: string | null;
}

export function refLabel(value: string | WireRef | null | undefined): string {
  if (value == null) return "—";
  if (typeof value === "string") return value;
  const kind = value.kind ? titleCase(value.kind) : "";
  const id = shortId(value.id ?? value.membership_id);
  if (kind && id !== "—") return `${kind} · ${id}`;
  return id !== "—" ? id : kind || "—";
}
