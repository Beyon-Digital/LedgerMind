//! One decision a person can act on: who asked, what, when, how much, and the
//! actions that are safe to take from a list. Approvals are decided inline;
//! accepting a suggestion first shows what will happen in a confirmation.

import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useId, useState } from "react";

import {
  Button,
  buttonVariants,
  Dialog,
  DialogClose,
  DialogContent,
  InlineError,
} from "@finops/ui/primitives";

import { workspaceKeys } from "../../lib/query";
import { ReadablePreview } from "../ask/ReadablePreview";
import { Link } from "../../lib/router";
import { useActiveTenant } from "../../lib/ui-hooks";
import type { PagedItems, ApprovalRow } from "../payments/paymentsLib";
import type { Suggestion } from "@finops/api-client";
import {
  acceptSuggestion,
  decideApprovalRow,
  decisionErrorText,
  formatAmount,
  hideDecision,
  PERMISSION_TEXT,
  type Decision,
} from "./decisions";

type Verdict = "APPROVE" | "REJECT";

export function DecisionRow({
  decision,
  baseCurrency,
}: {
  decision: Decision;
  baseCurrency: string | null;
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const titleId = useId();
  const [error, setError] = useState<string | null>(null);
  const [confirming, setConfirming] = useState(false);
  const [lastVerdict, setLastVerdict] = useState<Verdict | null>(null);

  const decide = useMutation({
    mutationFn: (verdict: Verdict) => decideApprovalRow(decision, verdict),
    onMutate: (verdict) => {
      setError(null);
      setLastVerdict(verdict);
    },
    onSuccess: () => {
      const key = workspaceKeys.approvals("REQUESTED", tenant);
      // Drop the row now; the refetch below confirms it.
      client.setQueryData<PagedItems<ApprovalRow>>(key, (old) =>
        old ? { ...old, items: old.items.filter((a) => a.approval_id !== decision.id) } : old,
      );
      void client.invalidateQueries({ queryKey: key });
      void client.invalidateQueries({ queryKey: workspaceKeys.approval(decision.id, tenant) });
      // A bill decision moves the bill itself, which lives under the books.
      if (decision.approval?.decider === "bill") {
        void client.invalidateQueries({ queryKey: workspaceKeys.books(tenant) });
      }
    },
    onError: (e) => setError(decisionErrorText(e)),
  });

  const accept = useMutation({
    mutationFn: () => acceptSuggestion(decision.id),
    onMutate: () => setError(null),
    onSuccess: () => {
      setConfirming(false);
      const key = workspaceKeys.suggestions(tenant);
      client.setQueryData<Suggestion[]>(key, (old) =>
        old ? old.filter((s) => s.id !== decision.id) : old,
      );
      void client.invalidateQueries({ queryKey: key });
      // Accepting posts a journal entry: balances and book-scoped reads move.
      void client.invalidateQueries({ queryKey: workspaceKeys.overview(tenant) });
      void client.invalidateQueries({ queryKey: workspaceKeys.books(tenant) });
    },
    onError: (e) => setError(decisionErrorText(e)),
  });

  const busy = decide.isPending || accept.isPending;
  const currency = decision.currency ?? baseCurrency;
  const canDecide = decision.approval !== null && decision.approval.decider !== "elsewhere";
  const openLabel =
    decision.approval?.decider === "elsewhere" || decision.trigger?.state === "awaiting"
      ? "Review"
      : "Open";
  // A failed or lapsed automatic run has nothing to decide: it can be set aside
  // for this browser session, like a suggestion.
  const canSetAside =
    decision.suggestion !== null ||
    decision.trigger?.state === "failed" ||
    decision.trigger?.state === "expired";

  return (
    <li className="flex flex-col gap-3 border-b border-border py-4 last:border-b-0">
      <div className="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
        <div className="flex min-w-0 flex-col gap-1">
          <p id={titleId} className="text-sm font-medium text-text">
            {decision.title}
          </p>
          {decision.detail ? <p className="text-sm text-text-2">{decision.detail}</p> : null}
          <p className="text-xs text-text-3">
            {[decision.who, decision.when].filter(Boolean).join(" · ")}
          </p>
        </div>
        {decision.amount ? (
          <p className="shrink-0 text-sm font-medium tabular-nums text-text sm:text-right">
            {formatAmount(decision.amount, currency)}
          </p>
        ) : null}
      </div>

      {decision.readable ? (
        <ReadablePreview preview={decision.readable} rule={decision.rule} showHeadline={false} />
      ) : decision.rule ? (
        <p className="m-0 text-sm font-medium text-text">{decision.rule.text}</p>
      ) : null}

      <div className="flex flex-wrap items-center gap-2">
        {canDecide ? (
          <>
            <Button
              size="compact"
              aria-describedby={titleId}
              disabled={busy}
              onClick={() => decide.mutate("APPROVE")}
            >
              {decide.isPending && lastVerdict === "APPROVE" ? "Approving" : "Approve"}
            </Button>
            <Button
              size="compact"
              aria-describedby={titleId}
              disabled={busy}
              onClick={() => decide.mutate("REJECT")}
            >
              {decide.isPending && lastVerdict === "REJECT" ? "Rejecting" : "Reject"}
            </Button>
          </>
        ) : null}
        {decision.suggestion?.canAccept ? (
          <Button
            size="compact"
            aria-describedby={titleId}
            disabled={busy}
            onClick={() => {
              setError(null);
              setConfirming(true);
            }}
          >
            Accept
          </Button>
        ) : null}
        {canSetAside ? (
          <Button
            size="compact"
            variant="ghost"
            aria-describedby={titleId}
            disabled={busy}
            onClick={() => hideDecision(decision.key)}
          >
            Not now
          </Button>
        ) : null}
        {decision.openHref ? (
          <Link
            href={decision.openHref}
            data-slot="button"
            aria-describedby={titleId}
            className={buttonVariants({ variant: "ghost", size: "compact" })}
          >
            {openLabel}
          </Link>
        ) : null}
      </div>

      {error && !confirming ? (
        <InlineError
          message={error}
          action={
            lastVerdict && decide.isError && error !== PERMISSION_TEXT ? (
              <Button
                size="compact"
                variant="ghost"
                disabled={busy}
                onClick={() => decide.mutate(lastVerdict)}
              >
                Try again
              </Button>
            ) : undefined
          }
        />
      ) : null}

      {decision.suggestion?.canAccept ? (
        <Dialog
          open={confirming}
          onOpenChange={(open) => {
            if (!accept.isPending) setConfirming(open);
            if (!open) setError(null);
          }}
        >
          <DialogContent
            title="Accept this suggestion?"
            description="This posts a journal entry to your books. Check the details first."
            footer={
              <>
                <DialogClose asChild>
                  <Button disabled={accept.isPending}>Not now</Button>
                </DialogClose>
                <Button
                  variant="primary"
                  disabled={accept.isPending}
                  onClick={() => accept.mutate()}
                >
                  {accept.isPending ? "Accepting" : "Accept"}
                </Button>
              </>
            }
          >
            <div className="flex flex-col gap-3">
              <p className="text-sm font-medium text-text">{decision.title}</p>
              {decision.detail ? <p className="text-sm text-text-2">{decision.detail}</p> : null}
              <dl className="flex flex-col gap-2 text-sm">
                {decision.amount ? (
                  <div className="flex flex-col gap-1">
                    <dt className="text-xs text-text-3">Amount</dt>
                    <dd className="tabular-nums text-text">
                      {formatAmount(decision.amount, currency)}
                    </dd>
                  </div>
                ) : null}
                {decision.suggestion.fields
                  .filter(
                    (field) =>
                      field.value !== decision.detail &&
                      !(decision.amount && field.label.toLowerCase() === "amount"),
                  )
                  .map((field) => (
                    <div key={field.label} className="flex flex-col gap-1">
                      <dt className="text-xs text-text-3">{field.label}</dt>
                      <dd className="text-text">
                        {Array.isArray(field.value) ? (
                          <ul className="flex flex-col gap-1">
                            {field.value.map((line, i) => (
                              <li key={i} className="tabular-nums">
                                {line}
                              </li>
                            ))}
                          </ul>
                        ) : (
                          field.value
                        )}
                      </dd>
                    </div>
                  ))}
              </dl>
              {error ? (
                <InlineError
                  message={error}
                  action={
                    error !== PERMISSION_TEXT ? (
                      <Button
                        size="compact"
                        variant="ghost"
                        disabled={accept.isPending}
                        onClick={() => accept.mutate()}
                      >
                        Try again
                      </Button>
                    ) : undefined
                  }
                />
              ) : null}
            </div>
          </DialogContent>
        </Dialog>
      ) : null}
    </li>
  );
}
