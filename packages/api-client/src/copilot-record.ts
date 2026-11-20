//! The record a person has open, as Copilot sees it (AI-first surface,
//! requirements 7.3 to 7.5, 9.4): the kinds the server resolves into context,
//! how a record is named, and the address the context travels in to the
//! full-page Copilot (`?context=kind:id&label=...`). The label is display only:
//! the server resolves the id itself. Shared by web and native.

import type { ContextRef } from "./copilot-types";

/** The kinds of record the server resolves into context for the model. */
export const RECORD_KINDS = [
  "invoice",
  "bill",
  "party",
  "item",
  "bank_line",
  "gst_return",
  "ai_action",
] as const;

export type RecordKind = (typeof RECORD_KINDS)[number];

/** A record in front of the person: what the server resolves, and how to name it. */
export interface RecordRef {
  kind: RecordKind;
  /** The record's id; for `gst_return`, `YYYY-MM` with an optional `:GSTIN`. */
  id: string;
  /** What the person calls it: shown in the chip and never trusted by the server. */
  label: string;
}

const KIND_WORDS: Record<RecordKind, string> = {
  invoice: "Invoice",
  bill: "Bill",
  party: "Contact",
  item: "Item",
  bank_line: "Bank line",
  gst_return: "GST return",
  ai_action: "Copilot change",
};

/** How a person names the kind of a record, for the chip. */
export function recordKindWords(kind: RecordKind): string {
  return KIND_WORDS[kind];
}

/** The longest label kept, in characters. */
export const MAX_LABEL = 80;

/** Is this a kind the server resolves into context? */
export function isRecordKind(value: string): value is RecordKind {
  return (RECORD_KINDS as readonly string[]).includes(value);
}

/** What a person calls a record in the chip: one line, at most `MAX_LABEL`
 * characters. */
export function recordLabel(label: string): string {
  const flat = label.replace(/\s+/g, " ").trim();
  return Array.from(flat).slice(0, MAX_LABEL).join("");
}

export const recordKey = (record: Pick<RecordRef, "kind" | "id">): string =>
  `${record.kind}:${record.id}`;

/** The reference a message carries for this record. */
export function contextRefOf(record: RecordRef): ContextRef {
  return { kind: record.kind, id: record.id, label: record.label };
}

/** `context=kind:id&label=...`, for the full-page Copilot. */
export function contextSearch(record: RecordRef): string {
  const params = new URLSearchParams({
    context: recordKey(record),
    label: record.label,
  });
  return params.toString();
}

/** The record an address names, or `null` when it names none that is well
 * formed. Only the first colon splits: a GST return's id holds another. */
export function recordFromSearch(search: string): RecordRef | null {
  const params = new URLSearchParams(search);
  return recordFromParams(params.get("context"), params.get("label"));
}

/** The record the `context` and `label` values of an address name, or `null`
 * when they name none that is well formed. */
export function recordFromParams(
  context: string | null | undefined,
  label: string | null | undefined,
): RecordRef | null {
  if (!context) return null;
  const at = context.indexOf(":");
  if (at < 1) return null;
  const kind = context.slice(0, at);
  const id = context.slice(at + 1);
  if (!isRecordKind(kind) || !id || id.length > 64) return null;
  return { kind, id, label: recordLabel(label ?? "") || recordKindWords(kind) };
}
