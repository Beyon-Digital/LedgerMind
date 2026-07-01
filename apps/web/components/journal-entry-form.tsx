"use client";

/**
 * Journal_Entry_Form — composes and submits a balanced `bookManualJournalEntry`
 * (design Component 9, Requirement 8).
 *
 * Responsibilities:
 * - Present `description`, `valueDate`, and one or more journal lines, each
 *   capturing an `accountNumber`, a `debitAmount`, and a `creditAmount` as
 *   `MonetaryString`s (Req 8.1).
 * - Keep the submit control disabled while the debit total ≠ the credit total,
 *   and always display the current debit total, credit total, and difference —
 *   all computed through the `Decimal_Engine` with exact-decimal arithmetic,
 *   never JS floating point (Req 8.2, 8.3).
 * - On a balanced submit, invoke `bookManualJournalEntry` transmitting each
 *   `debitAmount`/`creditAmount` as its exact `MonetaryString`, never through a
 *   float (Req 8.4).
 * - `success = true` → show a confirmation including the returned
 *   `aggregateVersion` and close the form (Req 8.5); `success = false` → show
 *   the returned `errorDetails` and retain the entered values (Req 8.6).
 * - Gate the booking action behind the `ledger:write` `Operation_Scope` via
 *   {@link ScopeGatedAction} — a usability mirror only (Req 8.7).
 *
 * Money is handled exclusively as `MonetaryString` over the `Decimal_Engine`;
 * no monetary value is ever a JS `number`. An empty amount field counts as
 * `"0"` for both totals and transmission; a non-empty amount that is not a valid
 * decimal string marks the form invalid and keeps submit disabled (rather than
 * being approximated).
 */

import { useCallback, useMemo, useState } from "react";
import { useClient } from "urql";

import { useOverlays } from "./overlay-provider";
import { ScopeGatedAction } from "./scope-gated-action";
import { bookManualJournalEntry } from "../lib/graphql/operations";
import type {
  JournalEntryInput,
  JournalLineInput,
  ResultErrorKind,
} from "../lib/graphql/types";
import {
  addMoney,
  asMonetary,
  equalsMoney,
  formatMoney,
  isMonetaryString,
  subtractMoney,
  type MonetaryString,
} from "../lib/money/decimal";

/** The `Operation_Scope` required to book a manual journal entry (Req 8.7). */
const REQUIRED_SCOPE = "ledger:write";

/** Zero in the canonical money domain; used for empty amount fields. */
const ZERO = "0" as MonetaryString;

/** One editable journal line; amounts are raw strings until validated. */
interface LineDraft {
  accountNumber: string;
  debitAmount: string;
  creditAmount: string;
}

/** A fresh, empty journal line. */
function emptyLine(): LineDraft {
  return { accountNumber: "", debitAmount: "", creditAmount: "" };
}

/** The submission lifecycle; success and error are terminal, retryable states. */
type Submission =
  | { status: "idle" }
  | { status: "submitting" }
  | { status: "success"; aggregateVersion: number }
  | { status: "error"; message: string };

/**
 * Interpret a raw amount field for arithmetic/transmission. An empty field is
 * `"0"`; a valid decimal string is branded verbatim (never parsed to a number,
 * Req 8.4); anything else is `null`, signalling an invalid entry.
 */
function readAmount(raw: string): MonetaryString | null {
  const trimmed = raw.trim();
  if (trimmed === "") {
    return ZERO;
  }
  return isMonetaryString(trimmed) ? (trimmed as MonetaryString) : null;
}

/**
 * The exact-decimal totals for a set of line drafts (Req 8.2, 8.3). `valid` is
 * `false` iff any non-empty amount is not a valid decimal string — in which
 * case the totals are still computed over the parseable amounts but the submit
 * gate must stay closed.
 */
export interface JournalTotals {
  debitTotal: MonetaryString;
  creditTotal: MonetaryString;
  difference: MonetaryString;
  balanced: boolean;
  valid: boolean;
}

/**
 * Compute the debit total, credit total, and their difference for `lines`
 * entirely through the `Decimal_Engine` (Req 8.3). The form is `balanced` iff
 * the exact-decimal debit total equals the credit total (Req 8.2).
 */
export function computeTotals(lines: readonly LineDraft[]): JournalTotals {
  let valid = true;
  const debits: MonetaryString[] = [];
  const credits: MonetaryString[] = [];

  for (const line of lines) {
    const debit = readAmount(line.debitAmount);
    const credit = readAmount(line.creditAmount);
    if (debit === null || credit === null) {
      valid = false;
    }
    debits.push(debit ?? ZERO);
    credits.push(credit ?? ZERO);
  }

  const debitTotal = addMoney(debits);
  const creditTotal = addMoney(credits);
  return {
    debitTotal,
    creditTotal,
    difference: subtractMoney(debitTotal, creditTotal),
    balanced: equalsMoney(debitTotal, creditTotal),
    valid,
  };
}

/** Human-readable copy for a classified operation-level failure (Req 8.6). */
function errorKindMessage(kind: ResultErrorKind): string {
  if (kind === "authorization") {
    return "You do not have permission to book journal entries for this context.";
  }
  if (kind === "authentication") {
    return "Your session is no longer valid. Please sign in again.";
  }
  return "We couldn't book the journal entry. Please try again.";
}

export interface JournalEntryFormProps {
  /**
   * Invoked after a successful booking so the host can close the Slideover
   * (Req 8.5). When omitted, the form falls back to the overlay manager's
   * `closeSlideover`.
   */
  onClose?: () => void;
}

/**
 * The manual journal-entry booking form, presented in a Slideover.
 */
export function JournalEntryForm({
  onClose,
}: JournalEntryFormProps): React.JSX.Element {
  const client = useClient();
  const overlays = useOverlays();

  const [description, setDescription] = useState("");
  const [valueDate, setValueDate] = useState("");
  const [lines, setLines] = useState<LineDraft[]>(() => [emptyLine()]);
  const [submission, setSubmission] = useState<Submission>({ status: "idle" });

  const totals = useMemo(() => computeTotals(lines), [lines]);
  const canSubmit =
    totals.balanced && totals.valid && submission.status !== "submitting";

  const updateLine = useCallback(
    (index: number, patch: Partial<LineDraft>) => {
      setLines((current) =>
        current.map((line, i) => (i === index ? { ...line, ...patch } : line)),
      );
    },
    [],
  );

  const addLine = useCallback(() => {
    setLines((current) => [...current, emptyLine()]);
  }, []);

  const removeLine = useCallback((index: number) => {
    setLines((current) =>
      current.length > 1 ? current.filter((_, i) => i !== index) : current,
    );
  }, []);

  const close = useCallback(() => {
    if (onClose) {
      onClose();
    } else {
      overlays.closeSlideover();
    }
  }, [onClose, overlays]);

  const handleSubmit = useCallback(
    (event: React.FormEvent<HTMLFormElement>) => {
      event.preventDefault();
      if (!canSubmit) {
        return;
      }

      // Build the input, transmitting each amount as its exact MonetaryString —
      // never through a float (Req 8.4). Empty amounts serialize as "0".
      const inputLines: JournalLineInput[] = lines.map((line) => {
        const debit = readAmount(line.debitAmount) ?? ZERO;
        const credit = readAmount(line.creditAmount) ?? ZERO;
        return {
          accountNumber: line.accountNumber,
          debitAmount: asMonetary(debit),
          creditAmount: asMonetary(credit),
        };
      });
      const input: JournalEntryInput = {
        description,
        valueDate,
        lines: inputLines,
      };

      setSubmission({ status: "submitting" });
      void bookManualJournalEntry(client, { input }).then((result) => {
        if (!result.ok) {
          // A classified operation error (e.g. 403) — retain values (Req 8.6).
          setSubmission({
            status: "error",
            message: errorKindMessage(result.kind),
          });
          return;
        }
        if (result.data.success) {
          // Confirmation incl. aggregateVersion, then close (Req 8.5).
          setSubmission({
            status: "success",
            aggregateVersion: result.data.aggregateVersion,
          });
          close();
        } else {
          // Show errorDetails and retain the entered values (Req 8.6).
          setSubmission({
            status: "error",
            message:
              result.data.errorDetails ?? "The journal entry was not booked.",
          });
        }
      });
    },
    [canSubmit, client, close, description, lines, valueDate],
  );

  return (
    <form
      data-command="journal-entry-form"
      onSubmit={handleSubmit}
      className="flex h-full flex-col gap-4"
      aria-label="Book manual journal entry"
    >
      <header>
        <h2 className="text-sm font-semibold text-ink">New journal entry</h2>
        <p className="mt-1 text-sm text-muted">
          Debits must equal credits before you can post to the ledger.
        </p>
      </header>

      <div className="space-y-1">
        <label htmlFor="je-description" className="text-sm font-medium text-ink">
          Description
        </label>
        <input
          id="je-description"
          type="text"
          value={description}
          onChange={(event) => setDescription(event.target.value)}
          className="w-full rounded-md border border-border bg-surface px-3 py-1.5 text-sm text-ink"
        />
      </div>

      <div className="space-y-1">
        <label htmlFor="je-value-date" className="text-sm font-medium text-ink">
          Value date
        </label>
        <input
          id="je-value-date"
          type="date"
          value={valueDate}
          onChange={(event) => setValueDate(event.target.value)}
          className="w-full rounded-md border border-border bg-surface px-3 py-1.5 text-sm text-ink"
        />
      </div>

      <fieldset className="space-y-3 border-0 p-0">
        <legend className="text-sm font-medium text-ink">Lines</legend>
        {lines.map((line, index) => (
          <div
            key={index}
            data-journal-line=""
            className="grid grid-cols-[1fr_1fr_1fr_auto] items-end gap-2"
          >
            <div className="space-y-1">
              <label
                htmlFor={`je-account-${index}`}
                className="text-xs text-muted"
              >
                Account #
              </label>
              <input
                id={`je-account-${index}`}
                type="text"
                value={line.accountNumber}
                onChange={(event) =>
                  updateLine(index, { accountNumber: event.target.value })
                }
                className="w-full rounded-md border border-border bg-surface px-2 py-1 font-mono text-sm text-ink"
              />
            </div>
            <div className="space-y-1">
              <label
                htmlFor={`je-debit-${index}`}
                className="text-xs text-muted"
              >
                Debit
              </label>
              <input
                id={`je-debit-${index}`}
                inputMode="decimal"
                value={line.debitAmount}
                onChange={(event) =>
                  updateLine(index, { debitAmount: event.target.value })
                }
                className="w-full rounded-md border border-border bg-surface px-2 py-1 text-right font-mono tabular-nums text-sm text-ink"
              />
            </div>
            <div className="space-y-1">
              <label
                htmlFor={`je-credit-${index}`}
                className="text-xs text-muted"
              >
                Credit
              </label>
              <input
                id={`je-credit-${index}`}
                inputMode="decimal"
                value={line.creditAmount}
                onChange={(event) =>
                  updateLine(index, { creditAmount: event.target.value })
                }
                className="w-full rounded-md border border-border bg-surface px-2 py-1 text-right font-mono tabular-nums text-sm text-ink"
              />
            </div>
            <button
              type="button"
              onClick={() => removeLine(index)}
              disabled={lines.length <= 1}
              aria-label={`Remove line ${index + 1}`}
              className="rounded-md border border-border px-2 py-1 text-sm text-muted disabled:opacity-40"
            >
              ✕
            </button>
          </div>
        ))}
        <button
          type="button"
          onClick={addLine}
          className="rounded-md border border-border px-3 py-1.5 text-sm font-medium text-ink"
        >
          Add line
        </button>
      </fieldset>

      {/* Running totals, always visible and computed via the Decimal_Engine. */}
      <dl className="grid grid-cols-3 gap-2 rounded-md border border-border bg-surface p-3 text-sm">
        <div>
          <dt className="text-xs text-muted">Debit total</dt>
          <dd
            data-debit-total=""
            className="text-right font-mono tabular-nums text-ink"
          >
            {formatMoney(totals.debitTotal)}
          </dd>
        </div>
        <div>
          <dt className="text-xs text-muted">Credit total</dt>
          <dd
            data-credit-total=""
            className="text-right font-mono tabular-nums text-ink"
          >
            {formatMoney(totals.creditTotal)}
          </dd>
        </div>
        <div>
          <dt className="text-xs text-muted">Difference</dt>
          <dd
            data-difference=""
            className={`text-right font-mono tabular-nums ${
              totals.balanced ? "text-ok" : "text-danger"
            }`}
          >
            {formatMoney(totals.difference)}
          </dd>
        </div>
      </dl>

      {!totals.valid && (
        <p role="alert" className="text-sm text-danger">
          One or more amounts is not a valid decimal value.
        </p>
      )}

      {submission.status === "success" && (
        <p
          role="status"
          data-submission="success"
          className="text-sm text-ok"
        >
          Journal entry booked. Aggregate version {submission.aggregateVersion}.
        </p>
      )}

      {submission.status === "error" && (
        <p role="alert" data-submission="error" className="text-sm text-danger">
          {submission.message}
        </p>
      )}

      <footer className="mt-auto flex items-center justify-end gap-2">
        <button
          type="button"
          onClick={close}
          className="rounded-md border border-border px-3 py-1.5 text-sm font-medium text-ink"
        >
          Cancel
        </button>
        {/* Booking action gated behind ledger:write (Req 8.7). */}
        <ScopeGatedAction required={REQUIRED_SCOPE}>
          <button
            type="submit"
            disabled={!canSubmit}
            className="rounded-md bg-accent px-3 py-1.5 text-sm font-medium text-white disabled:opacity-50"
          >
            {submission.status === "submitting" ? "Booking…" : "Book entry"}
          </button>
        </ScopeGatedAction>
      </footer>
    </form>
  );
}

export default JournalEntryForm;
