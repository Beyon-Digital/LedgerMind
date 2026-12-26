//! What can be done to many documents at once. Every operation is the one the
//! document's own screen uses and takes one document, so each is its own
//! command with its own receipt.

import { useQueryClient } from "@tanstack/react-query";
import {
  commandIdempotencyKey,
  describeTaxRefusal,
  type ExecutionResult,
  type JsonRecord,
} from "@finops/api-client";

import { usePrimaryBook } from "../../lib/finance";
import { invalidateLedgerWrites, invalidateMoneyInWrites, workspaceKeys } from "../../lib/query";
import { useActiveTenant } from "../../lib/ui-hooks";
import type { BulkAction } from "../common/list";
import { getDocumentHeader } from "../money-in/api";
import { todayIsoDate } from "../money-in/model";
import { command, failureMessage, succeeded, suiteKeys } from "../suite/api";
import type { DocumentRow } from "./api";

export const NO_BOOK = "This workspace has no books yet.";

const RULES: ReadonlyArray<readonly [RegExp, string]> = [
  [/document_not_draft/, "It is no longer a draft."],
  [/VERSION_CONFLICT|version_conflict|stale_version/, "It changed since this list was read."],
  [/PERIOD_CLOSED|period_closed|period_not_open/, "That period is closed."],
  [/series_requires_approval|APPROVAL_REQUIRED/, "It needs an approval first."],
  [/RATE_REQUIRED|rate_required/, "It needs an exchange rate. Open it to add one."],
  [/self_approval|not_an_approver/, "Another person has to approve it."],
];

/** Runs a command and turns anything but success into words. `attempt` is part
 * of the key, so only a new attempt is judged again. */
export async function sendOne(
  operation: string,
  payload: JsonRecord,
  attempt: string,
  bookId?: string | null,
): Promise<ExecutionResult> {
  const key = commandIdempotencyKey(operation, { payload, attempt });
  const result = await command(operation, payload, key, {}, bookId);
  if (!succeeded(result)) {
    const text = `${result.receipt?.error_code ?? ""} ${failureMessage(result)}`;
    throw new Error(
      RULES.find(([pattern]) => pattern.test(text))?.[1] ??
        describeTaxRefusal(text, { action: "issue" })?.sentence ??
        failureMessage(result),
    );
  }
  return result;
}

/** Read every list a document's change can move. */
export function useRefreshDocuments(): () => void {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  return () => {
    void client.invalidateQueries({ queryKey: suiteKeys.root() });
    void client.invalidateQueries({ queryKey: [...workspaceKeys.tenant(tenant), "money-out"] });
    void invalidateMoneyInWrites(client, tenant);
    void invalidateLedgerWrites(client, tenant);
  };
}

/** `commercial.document.discard`. A bill already registered with payables is
 * cancelled on its own screen instead. */
export function useDiscardDrafts(): BulkAction<DocumentRow> {
  const book = usePrimaryBook();
  return {
    id: "discard",
    label: "Discard",
    done: "discarded",
    danger: true,
    consequence: "This cannot be undone.",
    applies: (row) => row.status === "DRAFT" && !row.bill_id,
    run: (row, { attempt }) =>
      sendOne(
        "commercial.document.discard",
        { header_id: row.header_id, expected_version: row.row_version },
        attempt,
        book.data,
      ),
  };
}

/** `commercial.document.issue`, dated today as the review screen dates it. */
export function useIssueInvoices(): BulkAction<DocumentRow> {
  const book = usePrimaryBook();
  return {
    id: "issue",
    label: "Issue",
    done: "issued",
    consequence: "Dated today. An issued invoice can only be voided or credited.",
    applies: (row) => row.document_kind === "INVOICE" && row.status === "DRAFT",
    run: async (row, { attempt }) => {
      const header = await getDocumentHeader(row.header_id);
      const bookId = header?.book_id ?? book.data;
      if (!bookId) throw new Error(NO_BOOK);
      return sendOne(
        "commercial.document.issue",
        {
          header_id: row.header_id,
          // The version on screen: a draft edited since then is not issued unseen.
          expected_version: row.row_version,
          series_id: null,
          book_id: bookId,
          accounting_date: todayIsoDate(),
          issue_date: todayIsoDate(),
          approval_id: null,
          rate_version_id: null,
        },
        attempt,
        bookId,
      );
    },
  };
}
