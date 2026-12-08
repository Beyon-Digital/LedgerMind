//! One thing that waits for a person: who asked, what, when, how much, why it
//! waits, what it would change, and the actions that are safe from a list. The
//! server says how each row can be decided: approve or reject here, reject only
//! (a held AI approval nothing would run), the record's own screen, or nobody
//! from here. An accepted suggestion first shows what will happen.

import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { ArrowUpRight, MessageSquare } from "lucide-react";
import { useEffect, useId, useRef, useState } from "react";
import {
  decisionErrorText,
  describePayload,
  formatAmount,
  needWhen,
  PERMISSION_TEXT,
  readableView,
  type NeedItem,
} from "@finops/api-client";
import {
  Button,
  buttonVariants,
  CollapsingRow,
  Dialog,
  DialogClose,
  DialogContent,
  IconChip,
  InlineError,
  toast,
} from "@finops/ui/primitives";

import { openHref } from "../../app/notifications";
import { useHandToCopilot } from "../../app/copilot-context";
import { isRecordKind, recordLabel } from "../../app/copilot-record";
import { accountingApi } from "../../lib/accounting-api";
import { dropNeed } from "../../lib/needs-you-hooks";
import { stale, workspaceKeys } from "../../lib/query";
import { Link } from "../../lib/router";
import { useActiveTenant } from "../../lib/ui-hooks";
import { ChatProposalChange } from "../ask/ChatProposalChange";
import { ReadablePreview } from "../ask/ReadablePreview";
import { needIcon } from "../home/rowIcons";
import { decideNeed, type Verdict } from "./decisions";

/** Whether accepting here posts something that needs a second look first. */
function isSuggestionAccept(item: NeedItem): boolean {
  return item.decide.kind === "inline" && item.decide.approve.via === "copilot.suggestion.accept";
}

export function NeedRow({
  item,
  compact = false,
}: {
  item: NeedItem;
  /** Home lists several rows, so what a change does sits behind a disclosure;
   * Tasks shows it open, where the decision is made. */
  compact?: boolean;
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const titleId = useId();
  const { ask } = useHandToCopilot();
  const [error, setError] = useState<string | null>(null);
  const [confirming, setConfirming] = useState(false);
  const [lastVerdict, setLastVerdict] = useState<Verdict | null>(null);
  const [headline, setHeadline] = useState<string | null>(null);
  // Set when a decision lands: the row takes a tint, collapses, then leaves the lists.
  const [leaving, setLeaving] = useState<"success" | "neutral" | null>(null);
  const dropped = useRef(false);
  const chat =
    item.kind === "chat_proposal" && !item.readable && item.open?.href_kind === "conversation"
      ? item.open.id
      : null;

  const decide = item.decide;
  const accepting = isSuggestionAccept(item);
  const readable = readableView(item.readable);
  const href = openHref(item.open, item.id);

  const resolve = useMutation({
    mutationFn: (verdict: Verdict) => decideNeed(item, verdict),
    onMutate: (verdict) => {
      setError(null);
      setLastVerdict(verdict);
    },
    onSuccess: (_, verdict) => {
      setConfirming(false);
      setLeaving(verdict === "APPROVE" ? "success" : "neutral");
      toast.success(
        verdict === "REJECT" ? "Rejected" : accepting ? "Suggestion accepted" : "Approved",
      );
      if (item.kind === "approval") {
        void client.invalidateQueries({ queryKey: workspaceKeys.approvals("REQUESTED", tenant) });
        void client.invalidateQueries({ queryKey: workspaceKeys.approval(item.id, tenant) });
      }
      if (item.kind === "suggestion") {
        void client.invalidateQueries({ queryKey: workspaceKeys.suggestions(tenant) });
      }
      // A bill decision moves the bill, and an accepted suggestion posts a
      // journal: balances and book-scoped reads move.
      if (
        verdict === "APPROVE" &&
        (accepting || (decide.kind === "inline" && decide.approve.via === "payables.bill.decide"))
      ) {
        void client.invalidateQueries({ queryKey: workspaceKeys.overview(tenant) });
        void client.invalidateQueries({ queryKey: workspaceKeys.books(tenant) });
      }
    },
    onError: (e) => setError(decisionErrorText(e)),
  });
  const busy = resolve.isPending;

  // The row leaves the cached lists once it has collapsed, or when it unmounts first.
  const drop = () => {
    if (dropped.current) return;
    dropped.current = true;
    dropNeed(client, tenant, item.key);
  };
  const dropRef = useRef(drop);
  dropRef.current = drop;
  useEffect(
    () => () => {
      if (leaving) dropRef.current();
    },
    [leaving],
  );

  const askRecord = decide.kind === "reject_only" ? decide.ask_copilot : null;
  const askKind = askRecord && isRecordKind(askRecord.kind) ? askRecord.kind : null;
  const askCopilot =
    askRecord && askKind
      ? () =>
          ask({
            kind: askKind,
            id: askRecord.id,
            label: recordLabel(readable?.headline ?? item.detail ?? item.title),
          })
      : null;

  // What accepting posts, from the suggestion itself, once the dialog opens.
  const suggestions = useQuery({
    queryKey: workspaceKeys.suggestions(tenant),
    staleTime: stale.feed,
    retry: false,
    enabled: confirming,
    queryFn: ({ signal }) => accountingApi.pendingSuggestions(50, { signal }),
  });
  const suggestion = suggestions.data?.find((s) => s.id === item.id);
  const fields = suggestion
    ? describePayload(
        suggestion.proposed_amount && !("amount" in (suggestion.payload ?? {}))
          ? { ...suggestion.payload, amount: suggestion.proposed_amount }
          : suggestion.payload,
        item.currency,
      )
    : [];
  const amount = item.amount ? formatAmount(item.amount, item.currency) : null;
  const when = needWhen(item);

  return (
    <CollapsingRow
      as="li"
      leaving={leaving !== null}
      tone={leaving ?? "success"}
      onCollapsed={drop}
      className="last:[&>div]:border-b-0"
    >
      <div className="flex flex-col gap-3 border-b border-border py-4">
        <div className="flex flex-col gap-3 sm:flex-row sm:items-start sm:justify-between">
          <div className="flex min-w-0 gap-3">
            <IconChip icon={needIcon(item)} />
            <div className="flex min-w-0 flex-col gap-1">
              <p id={titleId} className="m-0 break-words text-sm font-medium text-text">
                {headline ?? item.title}
              </p>
              {item.detail ? <p className="m-0 text-sm text-text-2">{item.detail}</p> : null}
              <p className="m-0 text-xs text-text-3">
                {[item.who, when].filter(Boolean).join(" · ")}
              </p>
            </div>
          </div>
          {amount ? (
            <p className="m-0 shrink-0 text-sm font-medium whitespace-nowrap tabular-nums text-text sm:text-right">
              {amount}
            </p>
          ) : null}
        </div>

        {/* A change shown in words says more than the general reason. */}
        {headline ? null : <p className="m-0 text-sm text-text-2">{item.waiting_reason.words}</p>}

        {chat ? (
          <ChatProposalChange proposalId={item.id} conversationId={chat} onHeadline={setHeadline} />
        ) : null}

        {readable && compact ? (
          <details className="text-sm text-text-2">
            <summary className="cursor-pointer">What it changes</summary>
            <div className="pt-3">
              <ReadablePreview preview={readable} showHeadline={false} />
            </div>
          </details>
        ) : readable ? (
          <ReadablePreview preview={readable} showHeadline={false} />
        ) : null}

        {decide.kind === "reject_only" ? (
          <p className="m-0 text-sm font-medium text-text">{decide.why}</p>
        ) : null}
        {decide.kind === "none" ? (
          <p className="m-0 text-sm font-medium text-text">{decide.why}</p>
        ) : null}

        <div className="flex flex-wrap items-center gap-2">
          {decide.kind === "inline" ? (
            <>
              <Button
                size="compact"
                aria-describedby={titleId}
                pending={busy && lastVerdict === "APPROVE"}
                disabled={busy && lastVerdict !== "APPROVE"}
                onClick={() => {
                  if (accepting) {
                    setError(null);
                    setConfirming(true);
                  } else {
                    resolve.mutate("APPROVE");
                  }
                }}
              >
                {accepting ? "Accept" : "Approve"}
              </Button>
              <Button
                size="compact"
                aria-describedby={titleId}
                pending={busy && lastVerdict === "REJECT"}
                disabled={busy && lastVerdict !== "REJECT"}
                onClick={() => resolve.mutate("REJECT")}
              >
                Reject
              </Button>
            </>
          ) : null}
          {decide.kind === "reject_only" ? (
            <>
              <Button
                size="compact"
                aria-describedby={titleId}
                pending={busy}
                onClick={() => resolve.mutate("REJECT")}
              >
                Reject
              </Button>
              {askCopilot ? (
                <Button
                  size="compact"
                  variant="ghost"
                  aria-describedby={titleId}
                  disabled={busy}
                  onClick={askCopilot}
                >
                  <MessageSquare aria-hidden="true" />
                  Ask Copilot to do it
                </Button>
              ) : null}
            </>
          ) : null}
          {href ? (
            <Link
              href={href}
              data-slot="button"
              aria-describedby={titleId}
              className={buttonVariants({ variant: "ghost", size: "compact" })}
            >
              <ArrowUpRight aria-hidden="true" />
              {decide.kind === "open_record" ? "Review" : "Open"}
            </Link>
          ) : null}
        </div>

        {error && !confirming ? (
          <InlineError
            message={error}
            action={
              lastVerdict && resolve.isError && error !== PERMISSION_TEXT ? (
                <Button
                  size="compact"
                  variant="ghost"
                  disabled={busy}
                  onClick={() => resolve.mutate(lastVerdict)}
                >
                  Try again
                </Button>
              ) : undefined
            }
          />
        ) : null}

        {accepting ? (
          <Dialog
            open={confirming}
            onOpenChange={(open) => {
              if (!resolve.isPending) setConfirming(open);
              if (!open) setError(null);
            }}
          >
            <DialogContent
              title="Accept this suggestion?"
              description="This posts a journal entry to your books."
              footer={
                <>
                  <DialogClose asChild>
                    <Button disabled={resolve.isPending}>Not now</Button>
                  </DialogClose>
                  <Button
                    variant="primary"
                    disabled={resolve.isPending}
                    onClick={() => resolve.mutate("APPROVE")}
                  >
                    {resolve.isPending ? "Accepting" : "Accept"}
                  </Button>
                </>
              }
            >
              <div className="flex flex-col gap-3">
                <p className="m-0 text-sm font-medium text-text">{item.title}</p>
                {item.detail ? <p className="m-0 text-sm text-text-2">{item.detail}</p> : null}
                <dl className="flex flex-col gap-2 text-sm">
                  {amount ? (
                    <div className="flex flex-col gap-1">
                      <dt className="text-xs text-text-3">Amount</dt>
                      <dd className="whitespace-nowrap tabular-nums text-text">{amount}</dd>
                    </div>
                  ) : null}
                  {fields
                    .filter(
                      (field) =>
                        field.value !== item.detail &&
                        !(amount && field.label.toLowerCase() === "amount"),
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
                          disabled={resolve.isPending}
                          onClick={() => resolve.mutate("APPROVE")}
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
      </div>
    </CollapsingRow>
  );
}
