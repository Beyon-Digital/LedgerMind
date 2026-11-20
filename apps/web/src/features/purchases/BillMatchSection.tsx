//! The purchase order match of a bill, on the bill's review page. A bill that
//! has not been matched offers "Match to purchase order". A match outside the
//! tolerance says plainly that it waits for an approver and that the bill cannot
//! be posted until it is approved or rejected, and offers that decision. A
//! decided match shows its lines. Rejecting is terminal for the match, so it asks
//! first in a dialog that says so; only that dialog's final button is filled
//! danger.

import { useRef, useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import {
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  EmptyState,
  Field,
  InlineError,
  Skeleton,
  Textarea,
} from "@finops/ui/primitives";

import { workspaceKeys } from "../../lib/query";
import { queryError } from "../../lib/ui-hooks";
import { isOutcomeUnknown } from "../inventory/errors";
import { MovementNotice } from "../inventory/MovementParts";
import { newAttemptKey } from "../suite/api";
import { matchRefusal } from "./matchErrors";
import { decideBillMatch, type BillMatchRow } from "./matchApi";
import { useBillMatch, useMatchLines } from "./matchData";
import { MatchBillDialog, type BillToMatch } from "./MatchBillDialog";
import { MatchLines, MatchStatusBadge } from "./MatchParts";

/** A bill can be matched until it has been posted, rejected or cancelled. */
const MATCHABLE = new Set(["RECEIVED", "SUBMITTED", "APPROVED"]);

export function canMatchBill(lifecycle: string): boolean {
  return MATCHABLE.has(lifecycle);
}

const REASON_MAX = 200;

function useDecideMatch(match: BillMatchRow, decision: "APPROVE" | "REJECT") {
  const client = useQueryClient();
  const prefix = `match-${decision.toLowerCase()}`;
  const key = useRef(newAttemptKey(prefix));
  const [error, setError] = useState<string | null>(null);
  const mutation = useMutation({
    mutationFn: (reason: string | null) =>
      decideBillMatch({ match_id: match.match_id, decision, reason }, key.current),
    onSuccess: async () => {
      key.current = newAttemptKey(prefix);
      // The bill, its lifecycle and every purchase screen read what the decision changed.
      await client.invalidateQueries({ queryKey: workspaceKeys.tenant() });
    },
    onError: (reason) => {
      if (!isOutcomeUnknown(reason)) key.current = newAttemptKey(prefix);
      setError(
        matchRefusal(
          reason,
          decision === "APPROVE"
            ? "The match could not be approved. Try again."
            : "The match could not be rejected. Try again.",
        ),
      );
    },
  });
  return {
    run: (reason: string | null) => {
      setError(null);
      mutation.mutate(reason);
    },
    pending: mutation.isPending,
    error,
    clear: () => setError(null),
  };
}

function RejectMatchDialog({
  match,
  onOpenChange,
}: {
  match: BillMatchRow;
  onOpenChange: (open: boolean) => void;
}): React.JSX.Element {
  const [reason, setReason] = useState("");
  const client = useQueryClient();
  const key = useRef(newAttemptKey("match-reject"));
  const [error, setError] = useState<string | null>(null);
  const reject = useMutation({
    mutationFn: () =>
      decideBillMatch(
        { match_id: match.match_id, decision: "REJECT", reason: reason.trim() || null },
        key.current,
      ),
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: workspaceKeys.tenant() });
      onOpenChange(false);
    },
    onError: (failure) => {
      if (!isOutcomeUnknown(failure)) key.current = newAttemptKey("match-reject");
      setError(matchRefusal(failure, "The match could not be rejected. Try again."));
    },
  });
  return (
    <Dialog open onOpenChange={(next) => (reject.isPending ? undefined : onOpenChange(next))}>
      <DialogContent
        size="sm"
        title={`Reject the match on bill ${match.vendor_reference}?`}
        description="You cannot undo this."
        footer={
          <>
            <DialogClose asChild>
              <Button variant="secondary" disabled={reject.isPending}>
                Keep waiting
              </Button>
            </DialogClose>
            <Button
              variant="destructive-confirm"
              disabled={reject.isPending}
              onClick={() => {
                setError(null);
                reject.mutate();
              }}
            >
              {reject.isPending ? "Rejecting…" : "Reject match"}
            </Button>
          </>
        }
      >
        <p className="m-0 text-sm text-text-2">
          Nothing on this bill is taken off the order, and the bill cannot be matched again. The
          bill itself can then be posted.
        </p>
        <Field label="Reason" help="Optional. It is recorded with the decision.">
          {(c) => (
            <Textarea
              {...c}
              value={reason}
              maxLength={REASON_MAX}
              rows={3}
              disabled={reject.isPending}
              onChange={(e) => setReason(e.target.value)}
            />
          )}
        </Field>
        {error ? <InlineError message={error} /> : null}
      </DialogContent>
    </Dialog>
  );
}

function Decision({ match }: { match: BillMatchRow }): React.JSX.Element {
  const approve = useDecideMatch(match, "APPROVE");
  const [rejecting, setRejecting] = useState(false);
  return (
    <div className="flex flex-col gap-3">
      <p className="m-0 max-w-prose-spec text-sm text-text">
        {match.breach_count === 1
          ? "One line is outside the tolerance, so this match waits for an approver."
          : `${match.breach_count} lines are outside the tolerance, so this match waits for an approver.`}{" "}
        The bill cannot be posted until the match is approved or rejected.
      </p>
      <div className="flex flex-wrap items-center gap-2">
        <Button variant="secondary" disabled={approve.pending} onClick={() => approve.run(null)}>
          {approve.pending ? "Approving…" : "Approve match"}
        </Button>
        <Button variant="destructive" disabled={approve.pending} onClick={() => setRejecting(true)}>
          Reject match
        </Button>
      </div>
      {approve.error ? <InlineError message={approve.error} /> : null}
      {rejecting ? (
        <RejectMatchDialog match={match} onOpenChange={(open) => !open && setRejecting(false)} />
      ) : null}
    </div>
  );
}

function Lines({ match }: { match: BillMatchRow }): React.JSX.Element {
  const lines = useMatchLines(match.match_id);
  if (lines.isPending) {
    return (
      <div role="status" aria-label="Loading the matched lines" className="flex flex-col gap-2">
        <Skeleton className="h-11 w-full" />
        <Skeleton className="h-11 w-full" />
      </div>
    );
  }
  if (lines.error) {
    return (
      <InlineError
        message={queryError(lines.error)}
        action={
          <Button size="compact" onClick={() => void lines.refetch()}>
            Try again
          </Button>
        }
      />
    );
  }
  return <MatchLines lines={lines.data ?? []} />;
}

export function BillMatchSection({
  bill,
}: {
  bill: BillToMatch & { lifecycle: string };
}): React.JSX.Element {
  const found = useBillMatch(bill.bill_id);
  const [matching, setMatching] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);

  let body: React.ReactNode;
  if (found.isPending) {
    body = (
      <div role="status" aria-label="Loading the match" className="flex flex-col gap-2">
        <Skeleton className="h-11 w-full" />
      </div>
    );
  } else if (found.error) {
    body = (
      <InlineError
        message={queryError(found.error)}
        action={
          <Button size="compact" onClick={() => void found.refetch()}>
            Try again
          </Button>
        }
      />
    );
  } else if (found.data) {
    const match = found.data;
    body = (
      <div className="flex flex-col gap-4">
        <div className="flex flex-wrap items-center gap-2">
          <MatchStatusBadge status={match.status} />
        </div>
        {match.status === "PENDING_TOLERANCE" ? <Decision match={match} /> : null}
        {match.status === "REJECTED" ? (
          <p className="m-0 max-w-prose-spec text-sm text-text-2">
            The match was rejected. Nothing on this bill was taken off the order.
          </p>
        ) : null}
        <Lines match={match} />
      </div>
    );
  } else if (canMatchBill(bill.lifecycle)) {
    body = (
      <EmptyState
        message="This bill is not matched to a purchase order. Matching checks its quantities and prices against the order and what was received."
        action={
          <Button variant="secondary" onClick={() => setMatching(true)}>
            Match to purchase order
          </Button>
        }
      />
    );
  } else {
    body = (
      <p className="m-0 text-sm text-text-2">This bill was not matched to a purchase order.</p>
    );
  }

  return (
    <section aria-labelledby="bill-match" className="flex flex-col gap-3">
      <h2 id="bill-match" className="m-0 text-xl font-semibold text-text">
        Purchase order match
      </h2>
      {notice ? <MovementNotice message={notice} onDismiss={() => setNotice(null)} /> : null}
      {body}
      {matching ? (
        <MatchBillDialog
          bill={bill}
          onOpenChange={(open) => !open && setMatching(false)}
          onDone={setNotice}
        />
      ) : null}
    </section>
  );
}
