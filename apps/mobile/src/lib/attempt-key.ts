//! Idempotency keys. The server records a command once per key and repeats its
//! answer, a refusal included, to anyone who sends that key again. So:
//!
//! - An entry (an expense, a journal, a receipt, a contact) has a key of its own,
//!   held by the open form or the kept draft until the server answers. Two equal
//!   entries are two entries; a key made from the content would drop the second.
//! - A decision on one record (approve, issue, close) keeps its key only while
//!   its outcome is unknown, so what was refused once can be tried again.

import { useRef, useState } from "react";
import { ApiError } from "@finops/api-client";

/** RFC4122 v4 uuid without `crypto.randomUUID` (not guaranteed on Hermes). */
export function uuid(): string {
  const bytes = new Uint8Array(16);
  for (let i = 0; i < 16; i++) bytes[i] = Math.floor(Math.random() * 256);
  bytes[6] = (bytes[6]! & 0x0f) | 0x40;
  bytes[8] = (bytes[8]! & 0x3f) | 0x80;
  const hex = Array.from(bytes, (b) => b.toString(16).padStart(2, "0"));
  return `${hex.slice(0, 4).join("")}-${hex.slice(4, 6).join("")}-${hex.slice(6, 8).join("")}-${hex.slice(8, 10).join("")}-${hex.slice(10, 16).join("")}`;
}

/** `prefix-<uuid>`: one per confirmed attempt. */
export function attemptKey(prefix: string): string {
  return `${prefix}-${uuid()}`;
}

/** A recorded "no": nothing was written, and this key will only repeat it. */
export class Refused extends Error {}

/** The server has answered. A lost answer is not one: the same key must go
 * again, or the entry could be recorded twice. */
export function answered(error: unknown): boolean {
  if (error instanceof Refused) return true;
  if (!(error instanceof ApiError)) return false;
  // 501 is a feature that is not set up here: a definite no, not a failure.
  return (error.status >= 400 && error.status < 500) || error.status === 501;
}

/** A lost try had been recorded after all, and the form has changed since. */
export const CHANGED_AFTER_RECORDING =
  "Your first try was recorded, as it was then. Check it before saving this one.";

export const changedAfterRecording = (error: unknown): boolean =>
  error instanceof Error && error.message.includes("payload_digest_mismatch");

export interface EntryKey {
  /** This entry's key, whatever is in the form by now. If a lost try was
   * recorded after all, the server refuses changed content under its key rather
   * than recording a second entry. `scope` tells apart several commands. */
  key: (scope?: string) => string;
  /** Call with nothing when it is recorded, with the error when it is not. */
  settle: (error?: unknown, scope?: string) => void;
  /** The key of a try with no answer yet, to keep with a draft. */
  held: () => string | null;
  /** Goes on with a draft's try. */
  adopt: (key: string | null) => void;
}

export function useEntryKey(prefix: string): EntryKey {
  const keys = useRef(new Map<string, string>());
  const [entry] = useState<EntryKey>(() => ({
    key: (scope = "") => {
      const key = keys.current.get(scope) ?? attemptKey(prefix);
      keys.current.set(scope, key);
      return key;
    },
    settle: (error, scope = "") => {
      if (error === undefined || answered(error)) keys.current.delete(scope);
    },
    held: () => keys.current.get("") ?? null,
    adopt: (key) => {
      if (key) keys.current.set("", key);
      else keys.current.delete("");
    },
  }));
  return entry;
}

const waiting = new Map<string, string>();

/** Sends a decision on one record, with the key of its last try when that try
 * got no answer and a new one otherwise. `about` names the record and version. */
export async function decide<T>(
  prefix: string,
  about: unknown,
  send: (key: string) => Promise<T>,
): Promise<T> {
  const id = JSON.stringify([prefix, about]);
  const key = waiting.get(id) ?? attemptKey(prefix);
  waiting.set(id, key);
  try {
    const result = await send(key);
    waiting.delete(id);
    return result;
  } catch (error) {
    if (answered(error)) waiting.delete(id);
    throw error;
  }
}
