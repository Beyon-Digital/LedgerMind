//! One action over many rows. Most operations take one record, so the action's
//! own command runs once per row, each with its own receipt; an operation that
//! takes many is sent at most `MAX_BATCH` at a time, the server's cap. Every row
//! ends with an answer: done, or why not in words. Nothing is retried on its own.

import { ApiError } from "@finops/api-client";

import { queryError } from "../../../lib/ui-hooks";

/** `MAX_BATCH_ITEMS` in `apps/core/src/api/v2/wire.rs`. */
export const MAX_BATCH = 100;

export interface BulkContext {
  /** Part of the row's idempotency key. The same until the server records a
   * refusal, so a retry after a lost answer replays instead of repeating. */
  attempt: string;
  reason: string;
}

export interface BulkOutcome {
  id: string;
  /** `null` when it was done; otherwise why not. */
  error: string | null;
}

interface Common<Row> {
  rows: readonly Row[];
  rowId: (row: Row) => string;
  /** Asked before every request: the page was left, the workspace changed or
   * the person pressed Stop. */
  stopped: () => boolean;
  onOutcome: (outcome: BulkOutcome) => void;
}

export interface EachRow<Row> extends Common<Row> {
  run: (row: Row) => Promise<unknown>;
  /** The server answered and said no, so the next try is a new attempt. */
  onRefused?: (id: string) => void;
}

export interface ByBatch<Row> extends Common<Row> {
  /** Outcomes for the rows sent; a row it leaves out is reported as not known. */
  runBatch: (rows: readonly Row[]) => Promise<readonly BulkOutcome[]>;
}

export const NOT_TRIED = "Not tried.";

/** The request never got an answer, or nobody is signed in: the rows after it
 * would fail the same way. */
function endsTheRun(error: unknown): boolean {
  return (
    (error instanceof ApiError && (error.kind === "network" || error.kind === "unauthenticated")) ||
    (error instanceof DOMException && error.name === "AbortError")
  );
}

/** A machine reason, alone or with its detail: `document_not_draft:ISSUED`. */
const CODE = /^[A-Za-z]+(_[A-Za-z]+)+(:\S*)?$/;

/** Why a row was not done, as a person would say it. "[CODE] reason (409)" is
 * "reason", and a bare machine reason is never shown as it is. */
export function inWords(error: unknown): string {
  const text = queryError(error)
    .replace(/^\[[A-Z_]+\]\s*/, "")
    .replace(/\s*\(\d{3}\)\s*$/, "")
    .trim();
  if (/^(capability|scope):|^forbidden$/i.test(text)) {
    return "You do not have permission to do this.";
  }
  if (!CODE.test(text)) return text;
  const words = text.split(":")[0]!.replace(/_/g, " ").toLowerCase();
  return `Refused: ${words}.`;
}

/** Whether the server's answer was a definite no, rather than no answer. */
export const refused = (error: unknown): boolean =>
  !(error instanceof ApiError) || (error.status >= 400 && error.status < 500);

/** One command per row, in the order shown. */
export async function runEach<Row>({
  rows,
  rowId,
  run,
  stopped,
  onOutcome,
  onRefused,
}: EachRow<Row>): Promise<void> {
  let ended = false;
  for (const row of rows) {
    const id = rowId(row);
    if (ended || stopped()) {
      onOutcome({ id, error: NOT_TRIED });
      continue;
    }
    try {
      await run(row);
      onOutcome({ id, error: null });
    } catch (error) {
      ended = endsTheRun(error);
      if (!ended && refused(error)) onRefused?.(id);
      onOutcome({ id, error: inWords(error) });
    }
  }
}

/** One command per hundred rows. */
export async function runBatches<Row>({
  rows,
  rowId,
  runBatch,
  stopped,
  onOutcome,
}: ByBatch<Row>): Promise<void> {
  let ended = false;
  for (let from = 0; from < rows.length; from += MAX_BATCH) {
    const batch = rows.slice(from, from + MAX_BATCH);
    const tell = (error: string) => batch.forEach((row) => onOutcome({ id: rowId(row), error }));
    if (ended || stopped()) {
      tell(NOT_TRIED);
      continue;
    }
    try {
      const answers = new Map(
        (await runBatch(batch)).map((outcome) => [outcome.id, outcome.error] as const),
      );
      for (const row of batch) {
        const id = rowId(row);
        onOutcome({
          id,
          error: answers.has(id) ? answers.get(id)! : "No answer for this one. Check it.",
        });
      }
    } catch (error) {
      ended = endsTheRun(error);
      tell(inWords(error));
    }
  }
}
