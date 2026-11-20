//! The record a person has open, as Copilot sees it (requirements 7.3 to 7.5):
//! the pure model behind the composer's context chip.
//!
//! A record screen registers the record it shows. The shell keeps the list, so the
//! chip survives opening, closing and resizing the docked panel and navigating
//! within a screen. The newest registered record that the person has not removed
//! is the chip. Removing it is remembered only while that record stays open: once
//! its screen goes away the removal is forgotten, so opening the record again
//! offers it again. Below 1280px the chip travels to the full-page Copilot in the
//! address (`?context=kind:id&label=...`); the label is display only, because the
//! server resolves the id itself.

import type { ContextRef } from "@finops/api-client";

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
  const params = new URLSearchParams({ context: recordKey(record), label: record.label });
  return params.toString();
}

/** The record an address names, or `null` when it names none that is well
 * formed. Only the first colon splits: a GST return's id holds another. */
export function recordFromSearch(search: string): RecordRef | null {
  const params = new URLSearchParams(search);
  const raw = params.get("context");
  if (!raw) return null;
  const at = raw.indexOf(":");
  if (at < 1) return null;
  const kind = raw.slice(0, at);
  const id = raw.slice(at + 1);
  if (!isRecordKind(kind) || !id || id.length > 64) return null;
  const label = recordLabel(params.get("label") ?? "") || recordKindWords(kind);
  return { kind, id, label };
}

export interface RecordState {
  /** Records on screen, oldest first. */
  registered: RecordRef[];
  /** Keys of records whose chip the person removed. */
  removed: string[];
  /** Keys of records a person handed to Copilot from a list row (a Copilot
   * change has no screen of its own). They leave with the page that offered them. */
  asked: string[];
}

export const NO_RECORDS: RecordState = { registered: [], removed: [], asked: [] };

export type RecordAction =
  | { type: "register"; record: RecordRef }
  | { type: "unregister"; record: Pick<RecordRef, "kind" | "id"> }
  | { type: "remove"; key: string }
  /** A person chose "Ask Copilot" on a row: the record joins the chip even if
   * they removed it before. */
  | { type: "ask"; record: RecordRef }
  /** The page changed: what its rows handed to Copilot goes with it. */
  | { type: "leave" };

export function recordReducer(state: RecordState, action: RecordAction): RecordState {
  switch (action.type) {
    case "register": {
      const key = recordKey(action.record);
      return {
        ...state,
        registered: [...state.registered.filter((r) => recordKey(r) !== key), action.record],
      };
    }
    case "unregister": {
      const key = recordKey(action.record);
      return {
        registered: state.registered.filter((r) => recordKey(r) !== key),
        removed: state.removed.filter((k) => k !== key),
        asked: state.asked.filter((k) => k !== key),
      };
    }
    case "ask": {
      const key = recordKey(action.record);
      return {
        registered: [...state.registered.filter((r) => recordKey(r) !== key), action.record],
        removed: state.removed.filter((k) => k !== key),
        asked: [...state.asked.filter((k) => k !== key), key],
      };
    }
    case "leave": {
      if (state.asked.length === 0) return state;
      return {
        registered: state.registered.filter((r) => !state.asked.includes(recordKey(r))),
        removed: state.removed.filter((k) => !state.asked.includes(k)),
        asked: [],
      };
    }
    case "remove":
      return state.registered.some((r) => recordKey(r) === action.key) &&
        !state.removed.includes(action.key)
        ? { ...state, removed: [...state.removed, action.key] }
        : state;
  }
}

/** The chip: the newest registered record the person has not removed. */
export function currentRecord(state: RecordState): RecordRef | null {
  return [...state.registered].reverse().find((r) => !state.removed.includes(recordKey(r))) ?? null;
}
