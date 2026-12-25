//! One banking command and its answer in words: what the server refuses comes
//! back as an `EntryRefused`, and anything else keeps its own error.

import {
  ApiError,
  commandIdempotencyKey,
  type ExecutionResult,
  type JsonRecord,
} from "@finops/api-client";

import { command, failureMessage, succeeded } from "../suite/api";
import { EntryRefused } from "./entryWords";

/** Runs one command, keyed by its content so a retry replays it. Naming the
 * attempt as well lets what was refused be judged again. */
export async function send(
  operation: string,
  payload: JsonRecord,
  bookId?: string | null,
  attempt?: string,
): Promise<ExecutionResult> {
  const key = commandIdempotencyKey(operation, attempt ? { payload, attempt } : payload);
  let result;
  try {
    result = await command(operation, payload, key, {}, bookId);
  } catch (error) {
    if (error instanceof ApiError && error.status >= 400 && error.status < 500) {
      throw new EntryRefused(`${error.code ?? ""} ${error.message}`, error.message);
    }
    throw error;
  }
  if (!succeeded(result)) {
    const reason = failureMessage(result);
    throw new EntryRefused(`${result.receipt?.error_code ?? ""} ${reason}`, reason);
  }
  return result;
}
