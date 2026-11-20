//! "Ask Copilot" on a record (AI-first surface, requirement 9.4): the Ask tab
//! opens with the record as context. The record travels in the route as
//! `?context=kind:id&label=...`, as it does to the full-page Copilot on the web;
//! the label is display only, because the server resolves the id itself.

import {
  contextSearch,
  recordFromParams,
  recordLabel,
  type RecordKind,
  type RecordRef,
} from "@finops/api-client";

/** A record a screen shows: what the server resolves, and how to name it. */
export type AskRecord = { kind: RecordKind; id: string; label: string };

/** The Ask route that opens on a record. */
export function askRoute(record: AskRecord): string {
  const ref: RecordRef = { ...record, label: recordLabel(record.label) };
  return `/ask?${contextSearch(ref)}`;
}

/** The record the Ask route's params name, or `null` when they name none that
 * is well formed. */
export function askRecordFromParams(params: {
  context?: string | string[];
  label?: string | string[];
}): RecordRef | null {
  const one = (value: string | string[] | undefined): string | null =>
    Array.isArray(value) ? (value[0] ?? null) : (value ?? null);
  return recordFromParams(one(params.context), one(params.label));
}
