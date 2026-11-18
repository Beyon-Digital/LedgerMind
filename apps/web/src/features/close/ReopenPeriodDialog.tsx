//! "Reopen period": a CLOSED period comes back through a bound approval.
//!
//! request (reason) -> approval decided -> reopen with EXACTLY the reason and
//! expected_version the request returned. The dialog holds only what the
//! server returned; closing it forgets everything and nothing is stored on
//! this device. A person who cannot decide the approval is told to wait for
//! someone who can, and is offered a way to check again.

import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import type { FiscalPeriodRead } from "@finops/api-client";

import {
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  DialogTrigger,
  Field,
  InlineError,
  Textarea,
} from "@finops/ui/primitives";

import { getCapabilityScope } from "../../lib/preferences";
import { stale, workspaceKeys } from "../../lib/query";
import { getApproval } from "../../lib/workbench";
import {
  decideApproval,
  reopenPeriod,
  requestReopen,
  suiteKeys,
  type ReopenRequest,
} from "../suite/api";
import {
  expiryText,
  plainDate,
  plainError,
  reopenFailure,
  type ReopenFailure,
} from "./close-messages";

const REASON_MAX = 500;
const REOPEN_CAPABILITY = "period:reopen";
const DEAD_STATES = new Set(["REJECTED", "EXPIRED", "REVOKED", "CONSUMED"]);

const DEAD_STATE_TEXT: Record<string, string> = {
  REJECTED: "This request was rejected. Request again if the period still needs to reopen.",
  EXPIRED: "This approval expired. Request again.",
  REVOKED: "This approval was withdrawn. Request again.",
  CONSUMED: "This approval was already used. Request again.",
};

export function reasonProblem(reason: string): string | null {
  const length = reason.trim().length;
  if (length === 0) return "Give a reason.";
  if (length > REASON_MAX) return `Keep the reason to ${REASON_MAX} characters.`;
  return null;
}

export function ReopenPeriodDialog({
  bookId,
  period,
  size = "default",
  onReopened,
}: {
  bookId: string;
  period: Pick<FiscalPeriodRead, "id" | "name" | "start_date" | "end_date" | "state">;
  size?: "default" | "compact";
  onReopened?: (periodId: string) => void;
}): React.JSX.Element {
  const queryClient = useQueryClient();
  const [open, setOpen] = useState(false);
  const [reason, setReason] = useState("");
  const [touched, setTouched] = useState(false);
  // A new nonce makes the server open a fresh approval instead of replaying a
  // dead one. In memory only; it restarts at 1 whenever the dialog opens.
  const [nonce, setNonce] = useState(1);
  const [request, setRequest] = useState<ReopenRequest | null>(null);
  const [decided, setDecided] = useState(false);
  const [selfBlocked, setSelfBlocked] = useState(false);
  const [done, setDone] = useState(false);
  const [error, setError] = useState<ReopenFailure | null>(null);

  const scope = useQuery({
    queryKey: workspaceKeys.capabilities(),
    queryFn: ({ signal }) => getCapabilityScope({ signal }),
    staleTime: stale.tenants,
    enabled: open,
  });
  const holdsCapability = scope.data?.granted_capabilities.includes(REOPEN_CAPABILITY) ?? false;

  function refreshPeriods() {
    return Promise.all([
      queryClient.invalidateQueries({ queryKey: workspaceKeys.close() }),
      queryClient.invalidateQueries({ queryKey: suiteKeys.periods(bookId) }),
    ]);
  }

  const request$ = useMutation({
    mutationFn: () =>
      requestReopen(bookId, {
        fiscal_period_id: period.id,
        reason: reason.trim(),
        request_nonce: nonce,
      }),
    onSuccess: (result) => {
      setError(null);
      setRequest(result);
      setDecided(result.approval_state === "APPROVED");
    },
    onError: (e) => {
      const failure = reopenFailure(e);
      setError(failure);
      // The period may have moved on; make the page show where it really is.
      if (failure.kind === "not_closed" || failure.kind === "stale") void refreshPeriods();
    },
  });

  const approve$ = useMutation({
    mutationFn: async (req: ReopenRequest) => {
      // The reason and version are the ones the request returned, unchanged.
      if (!decided) {
        await decideApproval(req.approval_id, "APPROVE", null);
        setDecided(true);
      }
      await reopenPeriod(bookId, {
        fiscal_period_id: period.id,
        reason: req.reason,
        expected_version: req.expected_version,
        approval_id: req.approval_id,
      });
    },
    onSuccess: async () => {
      setError(null);
      setDone(true);
      onReopened?.(period.id);
      await refreshPeriods();
    },
    onError: (e) => {
      const failure = reopenFailure(e);
      if (failure.kind === "self_approval") {
        setSelfBlocked(true);
        setError(null);
        return;
      }
      setError(failure);
      if (failure.kind === "not_closed" || failure.kind === "stale") void refreshPeriods();
    },
  });

  const check$ = useMutation({
    mutationFn: (req: ReopenRequest) => getApproval(req.approval_id),
    onSuccess: (row, req) => {
      setError(null);
      setRequest({
        ...req,
        approval_state: row.state,
        expires_at: row.expires_at ?? req.expires_at,
      });
      if (row.state === "APPROVED") setDecided(true);
    },
    onError: (e) => setError({ kind: "other", text: plainError(e) }),
  });

  const busy = request$.isPending || approve$.isPending || check$.isPending;

  function resetFlow() {
    setReason("");
    setTouched(false);
    setNonce(1);
    setRequest(null);
    setDecided(false);
    setSelfBlocked(false);
    setDone(false);
    setError(null);
    request$.reset();
    approve$.reset();
    check$.reset();
  }

  function onOpenChange(next: boolean) {
    if (busy) return;
    setOpen(next);
    if (next) resetFlow();
  }

  function requestAgain() {
    setNonce((n) => n + 1);
    setRequest(null);
    setDecided(false);
    setSelfBlocked(false);
    setError(null);
    approve$.reset();
    check$.reset();
  }

  const problem = reasonProblem(reason);
  const heading = `Reopen ${period.name}`;
  const span = `${plainDate(period.start_date)} to ${plainDate(period.end_date)}`;

  // ---- what the dialog shows ------------------------------------------------
  const requestState = request?.approval_state ?? "";
  const requestDead = DEAD_STATES.has(requestState);
  const needsNewRequest =
    requestDead ||
    error?.kind === "stale" ||
    error?.kind === "expired" ||
    error?.kind === "decided";
  const approved = decided || requestState === "APPROVED";
  const checkingAccess = scope.isPending;
  const canDecide = !requestDead && !approved && !checkingAccess && holdsCapability && !selfBlocked;
  const waiting = !requestDead && !approved && !checkingAccess && !canDecide;
  const expiry = request && !requestDead ? expiryText(request.expires_at) : null;

  let footer: React.ReactNode;
  if (done) {
    footer = (
      <DialogClose asChild>
        <Button variant="primary">Done</Button>
      </DialogClose>
    );
  } else if (!request) {
    footer = (
      <>
        <DialogClose asChild>
          <Button variant="secondary" disabled={busy}>
            Cancel
          </Button>
        </DialogClose>
        <Button
          variant="primary"
          disabled={problem !== null || busy}
          onClick={() => request$.mutate()}
        >
          {request$.isPending ? "Requesting…" : "Request reopen"}
        </Button>
      </>
    );
  } else {
    footer = (
      <>
        <DialogClose asChild>
          <Button variant="secondary" disabled={busy}>
            Close
          </Button>
        </DialogClose>
        {needsNewRequest ? (
          <Button variant="primary" disabled={busy} onClick={requestAgain}>
            Request again
          </Button>
        ) : approved ? (
          <Button variant="primary" disabled={busy} onClick={() => approve$.mutate(request)}>
            {approve$.isPending ? "Reopening…" : "Reopen period"}
          </Button>
        ) : canDecide ? (
          <Button variant="primary" disabled={busy} onClick={() => approve$.mutate(request)}>
            {approve$.isPending ? "Reopening…" : "Approve and reopen"}
          </Button>
        ) : null}
      </>
    );
  }

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogTrigger asChild>
        <Button
          variant="secondary"
          size={size}
          aria-label={size === "compact" ? `Reopen period ${period.name}` : undefined}
        >
          Reopen period
        </Button>
      </DialogTrigger>
      <DialogContent title={heading} description={span} footer={footer}>
        {done ? (
          <p role="status" className="text-sm text-text">
            {period.name} is open again. Postings into it are possible, and its sign-offs and
            readiness results were cleared.
          </p>
        ) : (
          <>
            <p className="text-sm text-text-2">
              Postings into this period become possible again. Sign-offs and readiness results for
              it are cleared.
            </p>

            {!request ? (
              <>
                <Field
                  label="Reason"
                  required
                  help={`1 to ${REASON_MAX} characters. It is kept with the approval.`}
                  error={touched && problem ? problem : null}
                >
                  {(control) => (
                    <Textarea
                      {...control}
                      value={reason}
                      maxLength={REASON_MAX}
                      onChange={(e) => setReason(e.target.value)}
                      onBlur={() => setTouched(true)}
                      disabled={busy}
                    />
                  )}
                </Field>
                {error ? (
                  <InlineError
                    message={error.text}
                    action={
                      error.kind === "not_closed" ? (
                        <Button size="compact" onClick={() => void refreshPeriods()}>
                          Reload
                        </Button>
                      ) : undefined
                    }
                  />
                ) : null}
              </>
            ) : (
              <div className="flex flex-col gap-3">
                <p className="text-sm text-text">
                  <span className="font-medium">Reason:</span> {request.reason}
                </p>
                {requestDead ? (
                  <p role="status" className="text-sm text-text">
                    {DEAD_STATE_TEXT[requestState]}
                  </p>
                ) : approved ? (
                  <p role="status" className="text-sm text-text">
                    Approved. Reopening is the last step.
                  </p>
                ) : checkingAccess ? (
                  <p role="status" className="text-sm text-text-2">
                    Approval requested. Checking whether you can approve it…
                  </p>
                ) : canDecide ? (
                  <p role="status" className="text-sm text-text">
                    Approval requested. You hold the permission to approve it, and reopening happens
                    straight after.
                  </p>
                ) : (
                  <p role="status" className="text-sm text-text">
                    Waiting for another person with permission to approve.
                  </p>
                )}
                {expiry ? <p className="text-xs text-text-3">{expiry}</p> : null}
                {waiting ? (
                  <div>
                    <Button
                      variant="secondary"
                      size="compact"
                      disabled={busy}
                      onClick={() => check$.mutate(request)}
                    >
                      {check$.isPending ? "Checking…" : "Check again"}
                    </Button>
                  </div>
                ) : null}
                {error ? (
                  <InlineError
                    message={error.text}
                    action={
                      error.kind === "not_closed" ? (
                        <Button size="compact" onClick={() => void refreshPeriods()}>
                          Reload
                        </Button>
                      ) : undefined
                    }
                  />
                ) : null}
              </div>
            )}
          </>
        )}
      </DialogContent>
    </Dialog>
  );
}
