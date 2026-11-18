import { useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";

import type { ExecutionResult } from "@finops/api-client";

import { Button, Dialog, DialogContent, Field, InlineError, Textarea } from "@finops/ui/primitives";

import { usePrimaryBook } from "../../lib/finance";
import { queryError } from "../../lib/ui-hooks";
import {
  cancelClaimWithReason,
  decideClaim,
  expenseKeys,
  newReviewKey,
  outcomeOf,
  postApprovedClaim,
  submitForReview,
  type ClaimRow,
  type ReviewAction,
} from "./api";

type Confirming = "reject" | "cancel" | null;

const CONFIRM_COPY = {
  reject: {
    title: "Reject this claim",
    description: "The employee won't be reimbursed for it. You can add a reason they will see.",
    confirm: "Reject claim",
    reasonLabel: "Reason",
    reasonRequired: false,
  },
  cancel: {
    title: "Cancel this claim",
    description: "A cancelled claim can't be submitted again. Say why it is being cancelled.",
    confirm: "Cancel claim",
    reasonLabel: "Reason",
    reasonRequired: true,
  },
} as const;

/**
 * The review actions that are valid for the claim's lifecycle, and only those.
 * Draft: submit, cancel. Submitted: approve, reject. Approved: post.
 * A refused command (policy denial, missing permission, failure) shows inline
 * and is never shown as success.
 */
export function ClaimActions({ claim }: { claim: ClaimRow }) {
  const queryClient = useQueryClient();
  const book = usePrimaryBook();
  const [pending, setPending] = useState<ReviewAction | null>(null);
  const [message, setMessage] = useState<string | null>(null);
  const [confirming, setConfirming] = useState<Confirming>(null);
  const [reason, setReason] = useState("");
  const [reasonError, setReasonError] = useState<string | null>(null);
  // One key per attempt. A lost response retries with the same key; a definite
  // answer (done or refused) starts the next attempt fresh.
  const keys = useRef<Partial<Record<ReviewAction, string>>>({});

  const run = async (
    action: ReviewAction,
    call: (key: string) => Promise<ExecutionResult>,
  ): Promise<boolean> => {
    setPending(action);
    setMessage(null);
    const key = (keys.current[action] ??= newReviewKey(action, claim.claim_id));
    try {
      const outcome = outcomeOf(action, await call(key));
      delete keys.current[action];
      if (outcome.kind !== "ok") {
        setMessage(outcome.message);
        // A policy denial can still change the claim, so refresh the list.
        await queryClient.invalidateQueries({ queryKey: expenseKeys.claims() });
        return false;
      }
      await queryClient.invalidateQueries({ queryKey: expenseKeys.claims() });
      return true;
    } catch (error) {
      setMessage(queryError(error));
      return false;
    } finally {
      setPending(null);
    }
  };

  const busy = pending !== null;

  const submit = () => run("submit", (key) => submitForReview(claim, key));
  const approve = () => run("approve", (key) => decideClaim(claim.claim_id, "APPROVE", null, key));
  const post = () => {
    if (!book.data) {
      setMessage("This workspace has no accounting book yet, so the claim can't be posted.");
      return Promise.resolve(false);
    }
    const bookId = book.data;
    return run("post", (key) => postApprovedClaim(claim, bookId, key));
  };

  const confirm = async () => {
    if (!confirming) return;
    const copy = CONFIRM_COPY[confirming];
    const trimmed = reason.trim();
    if (copy.reasonRequired && !trimmed) {
      setReasonError("Enter a reason.");
      return;
    }
    setReasonError(null);
    // A refusal shows inline on the row, so the dialog closes either way.
    if (confirming === "reject") {
      await run("reject", (key) => decideClaim(claim.claim_id, "REJECT", trimmed || null, key));
    } else {
      await run("cancel", (key) => cancelClaimWithReason(claim.claim_id, trimmed, key));
    }
    setConfirming(null);
    setReason("");
  };

  const copy = confirming ? CONFIRM_COPY[confirming] : null;

  return (
    <div className="flex flex-col items-start gap-2 sm:items-end">
      <div className="flex flex-wrap gap-2">
        {claim.lifecycle === "DRAFT" ? (
          <>
            <Button size="compact" onClick={() => void submit()} disabled={busy}>
              {pending === "submit" ? "Submitting" : "Submit"}
            </Button>
            <Button
              size="compact"
              variant="destructive"
              onClick={() => setConfirming("cancel")}
              disabled={busy}
            >
              Cancel
            </Button>
          </>
        ) : null}
        {claim.lifecycle === "SUBMITTED" ? (
          <>
            <Button size="compact" onClick={() => void approve()} disabled={busy}>
              {pending === "approve" ? "Approving" : "Approve"}
            </Button>
            <Button
              size="compact"
              variant="destructive"
              onClick={() => setConfirming("reject")}
              disabled={busy}
            >
              Reject
            </Button>
          </>
        ) : null}
        {claim.lifecycle === "APPROVED" ? (
          <Button size="compact" onClick={() => void post()} disabled={busy}>
            {pending === "post" ? "Posting" : "Post"}
          </Button>
        ) : null}
      </div>
      {message ? (
        <InlineError
          message={message}
          className="sm:justify-end sm:text-right"
          action={
            <Button size="compact" variant="ghost" onClick={() => setMessage(null)}>
              Dismiss
            </Button>
          }
        />
      ) : null}
      <Dialog
        open={confirming !== null}
        onOpenChange={(open) => {
          if (!open && !busy) {
            setConfirming(null);
            setReason("");
            setReasonError(null);
          }
        }}
      >
        {copy ? (
          <DialogContent
            title={copy.title}
            description={copy.description}
            size="sm"
            footer={
              <>
                <Button onClick={() => setConfirming(null)} disabled={busy}>
                  Keep claim
                </Button>
                <Button
                  variant="destructive-confirm"
                  onClick={() => void confirm()}
                  disabled={busy}
                >
                  {busy ? "Working" : copy.confirm}
                </Button>
              </>
            }
          >
            <Field
              label={copy.reasonLabel}
              required={copy.reasonRequired}
              error={reasonError}
              help={copy.reasonRequired ? undefined : "Optional."}
            >
              {(control) => (
                <Textarea
                  {...control}
                  value={reason}
                  onChange={(event) => setReason(event.target.value)}
                />
              )}
            </Field>
          </DialogContent>
        ) : null}
      </Dialog>
    </div>
  );
}
