//! The record a person has open, as Copilot sees it (requirements 7.3 to 7.5):
//! the state behind the composer's context chip.
//!
//! A record screen registers the record it shows. The shell keeps the list, so the
//! chip survives opening, closing and resizing the docked panel and navigating
//! within a screen. The newest registered record that the person has not removed
//! is the chip. Removing it is remembered only while that record stays open: once
//! its screen goes away the removal is forgotten, so opening the record again
//! offers it again. Below 1280px the chip travels to the full-page Copilot in the
//! address (`?context=kind:id&label=...`); the label is display only, because the
//! server resolves the id itself.

import { recordKey, type RecordRef } from "@finops/api-client";

// The pure model of a record reference (kinds, labels, the address it travels
// in) is shared with the native app and lives in `@finops/api-client`.
export {
  MAX_LABEL,
  RECORD_KINDS,
  contextRefOf,
  contextSearch,
  isRecordKind,
  recordFromSearch,
  recordKey,
  recordKindWords,
  recordLabel,
} from "@finops/api-client";
export type { RecordKind, RecordRef } from "@finops/api-client";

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
