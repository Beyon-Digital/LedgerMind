//! One idempotency key for each thing a person does. A key made only from what
//! was typed is wrong: a second, identical entry replays the first one's answer
//! and is never recorded, though the screen says it was. So a key also carries
//! the mark of the form it was sent from.
//!
//! The mark is made when the form opens. It holds while nobody knows whether the
//! server did the work, so trying again records it once. It moves on after every
//! answer: after a refusal the next try is judged afresh, and after a success
//! the same details are a new entry.

import { useMemo, useRef } from "react";
import {
  ApiError,
  commandIdempotencyKey,
  commandResult,
  type ExecutionResult,
} from "@finops/api-client";

/** Answers that do not say whether the work was done. */
const UNSETTLED = new Set(["OUTCOME_UNKNOWN", "WRITE_IN_PROGRESS", "RETRYABLE_CONFLICT"]);

/** The server's recorded no, in words. */
export class Refused extends Error {}

/** The server answered and did nothing. Any other failure may have come after
 * the work was done. */
export function wasRefused(error: unknown): boolean {
  if (error instanceof Refused) return true;
  return (
    error instanceof ApiError &&
    error.status >= 400 &&
    error.status < 500 &&
    error.status !== 408 &&
    error.status !== 429 &&
    !UNSETTLED.has(error.code ?? "")
  );
}

export interface Attempt {
  /** Do one thing under one key: the same payload keeps its key until the
   * server answers. */
  hold: <T>(payload: unknown, send: (key: string) => Promise<T>) => Promise<T>;
  /** `hold`, for a call that answers with its receipt: anything but a recorded
   * success is thrown. */
  run: <T>(payload: unknown, send: (key: string) => Promise<ExecutionResult>) => Promise<T>;
}

export function newAttempt(operation: string): Attempt {
  let mark = globalThis.crypto.randomUUID();
  const moveOn = () => {
    mark = globalThis.crypto.randomUUID();
  };
  const hold = async <T>(payload: unknown, send: (key: string) => Promise<T>): Promise<T> => {
    try {
      const done = await send(commandIdempotencyKey(operation, { payload, mark }));
      moveOn();
      return done;
    } catch (error) {
      if (wasRefused(error)) moveOn();
      throw error;
    }
  };
  return {
    hold,
    run: <T>(payload: unknown, send: (key: string) => Promise<ExecutionResult>) =>
      hold(payload, async (key) => {
        const done = await send(key);
        if (done.receipt?.state !== "SUCCEEDED") {
          const { error_code: code, error_reason: reason } = done.receipt ?? {};
          throw new ApiError(409, "conflict", reason ?? code ?? "", code ?? undefined);
        }
        return commandResult<T>(done);
      }),
  };
}

/** The attempts of one opening of a form, one per operation it sends. */
export function useAttempt(operation: string): Attempt {
  const open = useRef<Attempt | null>(null);
  return useMemo(() => (open.current ??= newAttempt(operation)), [operation]);
}
