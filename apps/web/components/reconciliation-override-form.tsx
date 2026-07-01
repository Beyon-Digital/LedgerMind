"use client";

/**
 * Reconciliation_Override_Form — override an AI reconciliation decision with a
 * stated reason (design Component 10, Requirement 9).
 *
 * Responsibilities:
 * - Present fields for the `bankTransactionId`, the `matchedSystemEntityId`, and
 *   the `overrideReason` (Req 9.1).
 * - Keep the submit control disabled while the `overrideReason` is empty
 *   (Req 9.2).
 * - On a valid submit, invoke `overrideAiReconciliation` with the supplied
 *   `bankTransactionId`, `matchedSystemEntityId`, and `overrideReason` (Req 9.3).
 * - `success = true` → show a confirmation including the returned `reconciledAt`
 *   timestamp (Req 9.4); `success = false` → show an override-failed message and
 *   retain the user's entered values (Req 9.5).
 * - Gate the override action behind the `invoice:approve` `Operation_Scope` via
 *   {@link ScopeGatedAction} — a usability mirror only (Req 9.6).
 *
 * The `tenantId` is injected by the urql tenant exchange, so the form only
 * supplies the three user-entered fields. The component is presented in a
 * right-side Slideover by its caller (design Component 8 / overlay-provider).
 */

import { useCallback, useState } from "react";
import { useClient } from "urql";

import { useOverlays } from "./overlay-provider";
import { ScopeGatedAction } from "./scope-gated-action";
import { overrideAiReconciliation } from "../lib/graphql/operations";
import type { ResultErrorKind } from "../lib/graphql/types";

/** The `Operation_Scope` required to override a reconciliation (Req 9.6). */
const REQUIRED_SCOPE = "invoice:approve";

/**
 * Whether the submit gate is open: the `overrideReason` must be non-empty once
 * trimmed (Req 9.2). Exported so the Property 11 test (task 10.2) can assert the
 * gate equals reason-non-empty across all inputs.
 */
export function canSubmitOverride(overrideReason: string): boolean {
  return overrideReason.trim() !== "";
}

/** The submission lifecycle; success and error are terminal, retryable states. */
type Submission =
  | { status: "idle" }
  | { status: "submitting" }
  | { status: "success"; reconciledAt: string }
  | { status: "error"; message: string };

/** Human-readable copy for a classified operation-level failure (Req 9.5). */
function errorKindMessage(kind: ResultErrorKind): string {
  if (kind === "authorization") {
    return "You do not have permission to override reconciliations for this context.";
  }
  if (kind === "authentication") {
    return "Your session is no longer valid. Please sign in again.";
  }
  return "We couldn't override the reconciliation. Please try again.";
}

export interface ReconciliationOverrideFormProps {
  /**
   * Optionally seed the `bankTransactionId` (e.g. when launched from a
   * reconciliation row). The field remains editable.
   */
  initialBankTransactionId?: string;
  /**
   * Optionally seed the `matchedSystemEntityId`. The field remains editable.
   */
  initialMatchedSystemEntityId?: string;
  /**
   * Invoked after a successful override so the host can close the Slideover.
   * When omitted, the form falls back to the overlay manager's
   * `closeSlideover`.
   */
  onClose?: () => void;
}

/**
 * The AI reconciliation-override form, presented in a Slideover.
 */
export function ReconciliationOverrideForm({
  initialBankTransactionId = "",
  initialMatchedSystemEntityId = "",
  onClose,
}: ReconciliationOverrideFormProps): React.JSX.Element {
  const client = useClient();
  const overlays = useOverlays();

  const [bankTransactionId, setBankTransactionId] = useState(
    initialBankTransactionId,
  );
  const [matchedSystemEntityId, setMatchedSystemEntityId] = useState(
    initialMatchedSystemEntityId,
  );
  const [overrideReason, setOverrideReason] = useState("");
  const [submission, setSubmission] = useState<Submission>({ status: "idle" });

  const reasonProvided = canSubmitOverride(overrideReason);
  const canSubmit = reasonProvided && submission.status !== "submitting";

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

      // Invoke the mutation with the three supplied fields (Req 9.3); tenantId
      // is injected by the urql tenant exchange.
      setSubmission({ status: "submitting" });
      void overrideAiReconciliation(client, {
        bankTransactionId,
        matchedSystemEntityId,
        overrideReason,
      }).then((result) => {
        if (!result.ok) {
          // A classified operation error (e.g. 403) — retain values (Req 9.5).
          setSubmission({
            status: "error",
            message: errorKindMessage(result.kind),
          });
          return;
        }
        if (result.data.success) {
          // Confirmation incl. reconciledAt (Req 9.4).
          setSubmission({
            status: "success",
            reconciledAt: result.data.reconciledAt,
          });
        } else {
          // Override-failed message; retain the entered values (Req 9.5).
          setSubmission({
            status: "error",
            message: "The reconciliation override was not applied.",
          });
        }
      });
    },
    [canSubmit, client, bankTransactionId, matchedSystemEntityId, overrideReason],
  );

  return (
    <form
      data-command="reconciliation-override-form"
      onSubmit={handleSubmit}
      className="flex h-full flex-col gap-4"
      aria-label="Override AI reconciliation"
    >
      <header>
        <h2 className="text-sm font-semibold text-ink">
          Override reconciliation
        </h2>
        <p className="mt-1 text-sm text-muted">
          Correct a mismatched bank transaction and record why.
        </p>
      </header>

      <div className="space-y-1">
        <label
          htmlFor="ro-bank-transaction-id"
          className="text-sm font-medium text-ink"
        >
          Bank transaction ID
        </label>
        <input
          id="ro-bank-transaction-id"
          type="text"
          value={bankTransactionId}
          onChange={(event) => setBankTransactionId(event.target.value)}
          className="w-full rounded-md border border-border bg-surface px-3 py-1.5 font-mono text-sm text-ink"
        />
      </div>

      <div className="space-y-1">
        <label
          htmlFor="ro-matched-system-entity-id"
          className="text-sm font-medium text-ink"
        >
          Matched system entity ID
        </label>
        <input
          id="ro-matched-system-entity-id"
          type="text"
          value={matchedSystemEntityId}
          onChange={(event) => setMatchedSystemEntityId(event.target.value)}
          className="w-full rounded-md border border-border bg-surface px-3 py-1.5 font-mono text-sm text-ink"
        />
      </div>

      <div className="space-y-1">
        <label
          htmlFor="ro-override-reason"
          className="text-sm font-medium text-ink"
        >
          Override reason
        </label>
        <textarea
          id="ro-override-reason"
          value={overrideReason}
          onChange={(event) => setOverrideReason(event.target.value)}
          rows={3}
          className="w-full rounded-md border border-border bg-surface px-3 py-1.5 text-sm text-ink"
        />
      </div>

      {submission.status === "success" && (
        <p role="status" data-submission="success" className="text-sm text-ok">
          Reconciliation overridden. Reconciled at {submission.reconciledAt}.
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
        {/* Override action gated behind invoice:approve (Req 9.6). */}
        <ScopeGatedAction required={REQUIRED_SCOPE}>
          <button
            type="submit"
            disabled={!canSubmit}
            className="rounded-md bg-accent px-3 py-1.5 text-sm font-medium text-white disabled:opacity-50"
          >
            {submission.status === "submitting"
              ? "Overriding…"
              : "Override reconciliation"}
          </button>
        </ScopeGatedAction>
      </footer>
    </form>
  );
}

export default ReconciliationOverrideForm;
