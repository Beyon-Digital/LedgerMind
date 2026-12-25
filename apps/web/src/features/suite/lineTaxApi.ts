//! Saving a draft's tax: one line's choice, the place of supply or the tax
//! date, all through `commercial.document.update` under the `expected_version`
//! the person is looking at. Success is only a SUCCEEDED receipt; a refusal of
//! sections 3 and 4 comes back as its sentence, never as the raw token.

import {
  ApiError,
  financeV2Api,
  type CallOptions,
  type DocumentTaxInputs,
  type ExecutionResult,
  type JsonRecord,
} from "@finops/api-client";

import { newAttemptKey } from "./api";
import { describeTaxRefusal, type RefusalContext } from "./lineTax";

/** The draft being changed and the version the person saw. */
export interface DraftTarget {
  headerId: string;
  version: number;
  bookId: string | null;
}

/** A change to the draft's tax that did not go through, in words. */
export class TaxSaveError extends Error {
  constructor(
    message: string,
    /** The draft moved on: reload before trying again. */
    readonly conflict: boolean,
  ) {
    super(message);
    this.name = "TaxSaveError";
  }
}

const NOT_SAVED =
  "That change did not go through. Nothing was recorded, so it is safe to try again.";
const CONFLICT = "This draft changed since you opened it. Reload and try again.";

/** The words for a failed change: the refusal's sentence when it is one of
 * sections 3 and 4, a plain line for a lost update, else the server's reason. */
export function taxFailureMessage(
  code: string | null | undefined,
  reason: string | null | undefined,
  ctx: RefusalContext = {},
): string {
  const refusal = describeTaxRefusal(reason, ctx);
  if (refusal) return refusal.sentence;
  if (code === "VERSION_CONFLICT" || reason === "VERSION_CONFLICT") return CONFLICT;
  return reason || NOT_SAVED;
}

function failure(error: unknown, ctx: RefusalContext): TaxSaveError {
  if (error instanceof TaxSaveError) return error;
  if (error instanceof ApiError) {
    const conflict = error.code === "VERSION_CONFLICT" || error.status === 409;
    return new TaxSaveError(
      conflict ? CONFLICT : taxFailureMessage(error.code, error.message, ctx),
      conflict,
    );
  }
  return new TaxSaveError(error instanceof Error ? error.message : NOT_SAVED, false);
}

export interface DraftTaxPatch {
  /** The whole line set, when a line's choice changes or the tax is worked out again. */
  lines?: JsonRecord[];
  tax_date?: string;
  place_of_supply?: { value: string; reason?: string };
  /** One of the workspace's own GSTINs; `auto` takes an earlier choice back. */
  tax_registration_id?: string;
  /** What a person says about reverse charge, tax withheld or tax collected. */
  tax_inputs?: DocumentTaxInputs;
}

/** `commercial.document.update` with only tax fields. One person action is one
 * attempt: a fresh key per call, reused by the client for its own retries. */
export async function saveDraftTax(
  target: DraftTarget,
  patch: DraftTaxPatch,
  ctx: RefusalContext = {},
  options: CallOptions = {},
): Promise<void> {
  const payload: JsonRecord = {
    header_id: target.headerId,
    expected_version: target.version,
    ...(patch.lines ? { lines: patch.lines } : {}),
    ...(patch.tax_date ? { tax_date: patch.tax_date } : {}),
    ...(patch.place_of_supply ? { place_of_supply: patch.place_of_supply } : {}),
    ...(patch.tax_registration_id ? { tax_registration_id: patch.tax_registration_id } : {}),
    ...(patch.tax_inputs ? { tax_inputs: patch.tax_inputs as unknown as JsonRecord } : {}),
  };
  const headers = target.bookId ? { "x-book-id": target.bookId, ...options.headers } : undefined;
  let result: ExecutionResult;
  try {
    result = await financeV2Api.commandWithRecovery(
      "commercial.document.update",
      payload,
      newAttemptKey("draft-tax"),
      headers ? { ...options, headers } : options,
    );
  } catch (error) {
    throw failure(error, ctx);
  }
  if (result.receipt?.state === "SUCCEEDED") return;
  const code = result.receipt?.error_code;
  const reason = result.receipt?.error_reason;
  throw new TaxSaveError(
    taxFailureMessage(code, reason, ctx),
    code === "VERSION_CONFLICT" || reason === "VERSION_CONFLICT",
  );
}
