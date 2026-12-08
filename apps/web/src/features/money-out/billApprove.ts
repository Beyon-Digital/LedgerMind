//! "Save and approve": the existing submit, decide and post commands run in
//! order over a saved bill. It starts from wherever the server says the bill is,
//! so a retry carries on rather than repeating, and each step keeps its
//! idempotency key until the server records a refusal. It stops, in words, at
//! the first step that fails or needs another person.

import {
  ApiError,
  commandIdempotencyKey,
  type CallOptions,
  type ExecutionResult,
} from "@finops/api-client";

import { queryError } from "../../lib/ui-hooks";
import { postRefusal } from "../purchases/matchErrors";
import { failureMessage, succeeded } from "../suite/api";
import { decideBill, moneyOutReads, postBill, submitBill } from "./api";

/** What the three commands (and the register before them) need. */
export const APPROVE_CAPABILITIES = ["bill:draft", "bill:approve", "bill:post"] as const;

/** Moves only after a recorded refusal. */
export interface Attempts {
  current: number;
}

class Stopped extends Error {}

const NEEDS_ANOTHER = /self_approval|not_an_approver/;

async function step(
  attempts: Attempts,
  stopped: (reason: string) => string,
  run: () => Promise<ExecutionResult>,
): Promise<void> {
  let result: ExecutionResult;
  try {
    result = await run();
  } catch (error) {
    // An unknown outcome keeps its key; a definite refusal does not.
    if (error instanceof ApiError && error.status >= 400 && error.status < 500) {
      attempts.current += 1;
    }
    throw new Stopped(stopped(queryError(error)));
  }
  if (!succeeded(result)) {
    attempts.current += 1;
    throw new Stopped(stopped(failureMessage(result)));
  }
}

/** Returns null once the bill is posted, otherwise where it stopped and why. */
export async function approveBill(
  input: { billId: string; accountingDate: string; bookId: string },
  attempts: Attempts,
  options: CallOptions = {},
): Promise<string | null> {
  const { billId, accountingDate, bookId } = input;
  const read = async () => (await moneyOutReads.getBill(billId, options)).bill;
  const key = (operation: string, extra: Record<string, string | number> = {}) =>
    commandIdempotencyKey(`bill.approve.${operation}`, {
      bill_id: billId,
      accounting_date: accountingDate,
      epoch: attempts.current,
      ...extra,
    });
  try {
    let bill = await read();
    if (bill.duplicate_state === "SUSPECT") {
      return "Saved. It looks like a duplicate, so it was not sent for approval.";
    }
    if (bill.lifecycle === "RECEIVED") {
      await step(
        attempts,
        (reason) => `Saved, not sent for approval. ${reason}`,
        () => submitBill(billId, accountingDate, key("submit"), options),
      );
      bill = await read();
    }
    if (bill.lifecycle === "SUBMITTED") {
      await step(
        attempts,
        (reason) =>
          NEEDS_ANOTHER.test(reason)
            ? "Saved and sent for approval. Another person has to approve it."
            : `Saved and sent for approval, not approved. ${reason}`,
        () => decideBill(billId, "APPROVE", null, key("decide"), options),
      );
      bill = await read();
      if (bill.lifecycle === "SUBMITTED") {
        return "Saved and sent for approval. It is waiting for another approval.";
      }
    }
    if (bill.lifecycle === "APPROVED") {
      // Posting is gated by the commercial header's version, not the bill's.
      const header = await moneyOutReads.getCommercialHeader(bill.header_id, options);
      const version = Number(header.row_version);
      const date = bill.planned_accounting_date ?? accountingDate;
      await step(
        attempts,
        (reason) => `Approved, not posted. ${postRefusal(new Error(reason), reason)}`,
        () =>
          postBill(
            {
              bill_id: billId,
              header_id: bill.header_id,
              book_id: bill.book_id ?? bookId,
              accounting_date: date,
              expected_version: version,
            },
            key("post", { version }),
            options,
          ),
      );
      bill = await read();
    }
    return bill.lifecycle === "POSTED"
      ? null
      : `Saved, not posted. The bill is ${bill.lifecycle.toLowerCase()}.`;
  } catch (error) {
    if (error instanceof Stopped) return error.message;
    return `Saved. Its state couldn’t be checked. ${queryError(error)}`;
  }
}
