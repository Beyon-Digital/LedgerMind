//! The receipt rules of the person-only commands behind Needs you, Done for you,
//! the notifications cursor and Autonomy: a command can answer HTTP 200 with a
//! DENIED or FAILED receipt, so success is only ever `SUCCEEDED`, and a refusal
//! is read from the receipt's reason or from the HTTP error's. Mirrors the web
//! `done-for-you-hooks` helpers.

import {
  ApiError,
  financeV2Api,
  type CallOptions,
  type ExecutionResult,
  type JsonRecord,
} from "@finops/api-client";

import { Refused, attemptKey } from "./attempt-key";

/** A command that answered but did not succeed, with the reason the server gave. */
export class CommandRefused extends Refused {
  constructor(readonly reason: string) {
    super(reason);
    this.name = "CommandRefused";
  }
}

/** The receipt's own verdict: a command can answer HTTP 200 with a refusal. */
export function resultOf<T>(result: ExecutionResult): T {
  const receipt = result.receipt;
  if (receipt?.state !== "SUCCEEDED") {
    throw new CommandRefused(
      receipt?.error_reason ?? receipt?.error_code ?? "",
    );
  }
  return receipt.result as unknown as T;
}

/** Throw [`CommandRefused`] unless the command's receipt says it succeeded. */
export function ensureSucceeded(result: ExecutionResult): void {
  resultOf<unknown>(result);
}

/** An HTTP error reads `[CODE] reason (status)`; the reason is what is between
 * the code and the status. Anything else is already a bare reason. */
function bareReason(message: string): string {
  return /^\[[A-Z_]+\] (.*) \(\d{3}\)$/s.exec(message)?.[1] ?? message;
}

/** The reason a refused command carries, whether it came as a receipt or as an
 * HTTP error. */
export function refusalReason(error: unknown): string {
  if (error instanceof CommandRefused) return error.reason;
  if (error instanceof ApiError) return bareReason(error.message);
  return error instanceof Error ? error.message : "";
}

/** Run a command as the person with a fresh key for this attempt, retrying a
 * transport failure with the same key and then resolving the recorded outcome
 * (`commandWithRecovery`). Throws [`CommandRefused`] unless it succeeded. */
export async function runAttempt<T>(
  operation: string,
  payload: JsonRecord,
  options: CallOptions = {},
): Promise<T> {
  const result = await financeV2Api.commandWithRecovery(
    operation,
    payload,
    attemptKey(operation),
    options,
  );
  return resultOf<T>(result);
}
