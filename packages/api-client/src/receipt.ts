//! What a finance command recorded.

import { ApiError } from "./errors";
import type { ExecutionResult } from "./finance-v2.generated";

/** The result of a command that went through. A refusal can be recorded and
 * answered with 200, which is not a success: it is thrown as one. */
export function recordedResult<T>(done: ExecutionResult): T {
  const { state, error_code: code, error_reason: reason } = done.receipt;
  if (state !== "SUCCEEDED")
    throw new ApiError(
      409,
      "conflict",
      reason ?? code ?? "",
      code ?? undefined,
    );
  return done.receipt.result as unknown as T;
}
