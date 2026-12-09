//! Banking → To review: every statement line still waiting, whatever session it
//! is in. A line whose payment is already in the books, or with a suggestion, is
//! matched after a one-line confirmation; any other is categorized. Setting aside and excluding belong to a reconciliation, so
//! they are offered only for a line in an open one.

import { useState } from "react";
import { useInfiniteQuery, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Check, MoreHorizontal } from "@finops/ui/icons";
import { ApiError, commandIdempotencyKey, formatAmount, type JsonRecord } from "@finops/api-client";
import { PageHeader } from "@finops/ui";
import {
  Button,
  buttonVariants,
  ChoiceTiles,
  Dialog,
  DialogClose,
  DialogContent,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
  EmptyState,
  Field,
  IconChip,
  InlineError,
  Input,
  Skeleton,
} from "@finops/ui/primitives";

import {
  invalidateLedgerWrites,
  invalidateMoneyInWrites,
  stale,
  workspaceKeys,
} from "../../lib/query";
import { currentPath, Link, replace, useSearch } from "../../lib/router";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { accountSummaries, listKeys, reviewQueue, type ReviewLine } from "../lists/api";
import { command, failureMessage, resultOf, succeeded } from "../suite/api";
import { fetchMatch, matchCommitPayload, matchConfirmPayload } from "./bankingLib";
import { CategorizeDialog, useLineBook } from "./CategorizeDialog";
import { EntryRefused } from "./entryWords";

const ALL = "all";

type Pending =
  | { kind: "match"; line: ReviewLine }
  | { kind: "separate"; line: ReviewLine }
  | { kind: "categorize"; line: ReviewLine; separate?: boolean }
  | { kind: "aside"; line: ReviewLine }
  | { kind: "exclude"; line: ReviewLine };

const lineName = (line: ReviewLine) =>
  line.payee ?? line.description ?? line.reference ?? "Bank line";

/** Runs one command, keyed by its content so a retry replays it. */
async function send(operation: string, payload: JsonRecord, bookId?: string | null) {
  const key = commandIdempotencyKey(operation, payload);
  let result;
  try {
    result = await command(operation, payload, key, {}, bookId);
  } catch (error) {
    if (error instanceof ApiError && error.status >= 400 && error.status < 500) {
      throw new EntryRefused(`${error.code ?? ""} ${error.message}`, error.message);
    }
    throw error;
  }
  if (!succeeded(result)) {
    const reason = failureMessage(result);
    throw new EntryRefused(`${result.receipt?.error_code ?? ""} ${reason}`, reason);
  }
  return result;
}

/** Confirm then commit the suggested match, from whichever step it has reached. */
async function matchLine(matchId: string): Promise<void> {
  const match = await fetchMatch(matchId);
  if (!match) throw new Error("That suggestion is gone. Reload and try again.");
  if (match.state === "COMMITTED") return;
  let version: number | null = match.row_version;
  if (match.state === "PROPOSED") {
    const confirmed = await send("recon.match.confirm", matchConfirmPayload(matchId, version));
    const next = resultOf(confirmed).row_version;
    version = typeof next === "number" ? next : null;
  }
  await send("recon.match.commit", matchCommitPayload(matchId, version));
}

function ConfirmDialog({
  pending,
  onClose,
  onDone,
}: {
  pending: Exclude<Pending, { kind: "categorize" | "separate" }>;
  onClose: () => void;
  onDone: () => void;
}): React.JSX.Element {
  const { line, kind } = pending;
  const [reason, setReason] = useState("");
  const [submitted, setSubmitted] = useState(false);
  const money = formatAmount(line.amount, line.currency);
  const { bookId } = useLineBook(line);
  const recorded = kind === "match" ? line.recorded_entry : null;
  const words = {
    match: {
      title: "Match this line?",
      description: `${money} to ${recorded?.label ?? line.suggestion?.label ?? "the suggestion"}`,
      confirm: "Match",
      done: "Matched",
    },
    aside: {
      title: "Set this line aside?",
      description: `${money} · ${lineName(line)}`,
      confirm: "Set aside",
      done: "Set aside",
    },
    exclude: {
      title: "Exclude this line?",
      description: `${money} · ${lineName(line)}`,
      confirm: "Exclude",
      done: "Excluded",
    },
  }[kind];
  const run = useMutation({
    mutationFn: async () => {
      if (recorded) {
        // Points the line at the entry already there: nothing is posted.
        await send(
          "banking.line.categorize",
          {
            bank_line_id: line.bank_line_id,
            book_id: bookId!,
            match_journal_id: recorded.journal_id,
          },
          bookId,
        );
        return;
      }
      if (kind === "match") {
        await matchLine(line.suggestion!.match_id);
        return;
      }
      await send(kind === "aside" ? "recon.line.park" : "recon.line.ignore", {
        session_id: line.open_session_id!,
        bank_line_id: line.bank_line_id,
        reason: reason.trim() || null,
      });
    },
    meta: { success: words.done },
    onSuccess: onDone,
  });
  const confirm = () => {
    setSubmitted(true);
    if (kind === "exclude" && !reason.trim()) return;
    run.mutate();
  };
  return (
    <Dialog open onOpenChange={(open) => !open && !run.isPending && onClose()}>
      <DialogContent
        title={words.title}
        description={words.description}
        size="sm"
        footer={
          <>
            <DialogClose asChild>
              <Button disabled={run.isPending}>Cancel</Button>
            </DialogClose>
            <Button
              variant="primary"
              pending={run.isPending}
              disabled={recorded != null && !bookId}
              onClick={confirm}
            >
              {words.confirm}
            </Button>
          </>
        }
      >
        {kind === "exclude" ? (
          <Field label="Reason" required error={submitted && !reason.trim() ? "Say why." : null}>
            {(control) => (
              <Input
                {...control}
                value={reason}
                autoComplete="off"
                onChange={(event) => setReason(event.target.value)}
              />
            )}
          </Field>
        ) : null}
        {run.isError ? <InlineError message={queryError(run.error)} /> : null}
      </DialogContent>
    </Dialog>
  );
}

function Line({
  line,
  onAct,
}: {
  line: ReviewLine;
  onAct: (pending: Pending) => void;
}): React.JSX.Element {
  const incoming = line.direction === "IN";
  const name = lineName(line);
  return (
    <li className="flex flex-col gap-2 rounded-card border border-border bg-surface p-3 md:flex-row md:items-center md:gap-4">
      <div className="flex min-w-0 flex-1 items-center gap-3">
        <IconChip icon={incoming ? "money-in" : "money-out"} />
        <div className="flex min-w-0 flex-1 flex-col">
          <span className="truncate text-base font-medium text-text">{name}</span>
          <span className="truncate text-xs text-text-3">
            {`${shortDate(line.booking_date)} · ${line.bank_account_name}`}
          </span>
          {line.recorded_entry ? (
            <span className="truncate text-sm text-text-2">
              {`${line.recorded_entry.label} · ${shortDate(line.recorded_entry.accounting_date)}`}
            </span>
          ) : line.suggestion ? (
            <span className="truncate text-sm text-text-2">{line.suggestion.label}</span>
          ) : null}
        </div>
        <div className="flex shrink-0 flex-col items-end">
          <span className="text-base font-semibold whitespace-nowrap tabular-nums text-text">
            {formatAmount(line.amount, line.currency)}
          </span>
          <span className="text-xs text-text-3">{incoming ? "Money in" : "Money out"}</span>
        </div>
      </div>
      <div className="flex shrink-0 items-center justify-end gap-2">
        {line.recorded_entry ? (
          <Button
            variant="ghost"
            size="compact"
            aria-label={`Not the same payment: ${name}`}
            onClick={() => onAct({ kind: "separate", line })}
          >
            Not the same payment
          </Button>
        ) : null}
        {line.recorded_entry || line.suggestion ? (
          <Button
            size="compact"
            aria-label={`Match ${name}`}
            onClick={() => onAct({ kind: "match", line })}
          >
            <Check aria-hidden="true" />
            Match
          </Button>
        ) : (
          <Button
            size="compact"
            aria-label={`Categorize ${name}`}
            onClick={() => onAct({ kind: "categorize", line })}
          >
            Categorize
          </Button>
        )}
        {line.open_session_id ? (
          <DropdownMenu modal={false}>
            <DropdownMenuTrigger asChild>
              <Button variant="ghost" size="icon" aria-label={`More for ${name}`}>
                <MoreHorizontal aria-hidden="true" />
              </Button>
            </DropdownMenuTrigger>
            <DropdownMenuContent align="end">
              {line.suggestion && !line.recorded_entry ? (
                <DropdownMenuItem onSelect={() => onAct({ kind: "categorize", line })}>
                  Categorize
                </DropdownMenuItem>
              ) : null}
              <DropdownMenuItem onSelect={() => onAct({ kind: "aside", line })}>
                Set aside
              </DropdownMenuItem>
              <DropdownMenuItem onSelect={() => onAct({ kind: "exclude", line })}>
                Exclude
              </DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>
        ) : null}
      </div>
    </li>
  );
}

export function ReviewQueuePage(): React.JSX.Element {
  const tenant = useActiveTenant();
  const queryClient = useQueryClient();
  const account = new URLSearchParams(useSearch()).get("account") ?? ALL;
  const [pending, setPending] = useState<Pending | null>(null);
  const summaries = useQuery({
    queryKey: listKeys.accountSummaries(tenant),
    staleTime: stale.overview,
    queryFn: ({ signal }) => accountSummaries({ signal }),
  });
  const queue = useInfiniteQuery({
    queryKey: [...listKeys.reviewQueue(tenant), account],
    staleTime: stale.feed,
    initialPageParam: undefined as string | undefined,
    queryFn: ({ pageParam, signal }) =>
      reviewQueue(
        {
          bank_account_id: account === ALL ? undefined : account,
          cursor: pageParam,
          limit: 50,
        },
        { signal },
      ),
    getNextPageParam: (last) => last.next_cursor ?? undefined,
  });
  const lines = queue.data?.pages.flatMap((page) => page.items) ?? [];
  // A filter is offered only when there is more than one place to look.
  const waiting = (summaries.data ?? []).filter(
    (s) => s.to_review_count > 0 || s.bank_account_id === account,
  );

  const done = () => {
    setPending(null);
    void Promise.all([
      queryClient.invalidateQueries({ queryKey: workspaceKeys.banking(tenant) }),
      queryClient.invalidateQueries({ queryKey: [...workspaceKeys.tenant(tenant), "money-out"] }),
      invalidateLedgerWrites(queryClient, tenant),
      invalidateMoneyInWrites(queryClient, tenant),
    ]);
  };

  return (
    <div className="mx-auto flex w-full max-w-app flex-col gap-4">
      <PageHeader title="To review" />
      {waiting.length > 1 ? (
        <ChoiceTiles<string>
          layout="bar"
          label="Bank account"
          value={account}
          onChange={(next) =>
            replace(
              next === ALL ? currentPath() : `${currentPath()}?account=${encodeURIComponent(next)}`,
            )
          }
          options={[
            { value: ALL, label: "All accounts", icon: "bank" },
            ...waiting.map((s) => ({
              value: s.bank_account_id,
              label: `${s.display_name} · ${s.to_review_count}`,
              icon: "bank" as const,
            })),
          ]}
        />
      ) : null}
      {queue.isError && lines.length === 0 ? (
        <InlineError
          message={`Couldn’t load the lines to review. ${queryError(queue.error)}`}
          action={
            <Button size="compact" onClick={() => void queue.refetch()}>
              Try again
            </Button>
          }
        />
      ) : queue.isLoading ? (
        <div role="status" aria-label="Loading lines" className="flex flex-col gap-2">
          <Skeleton className="h-16 w-full" />
          <Skeleton className="h-16 w-full" />
        </div>
      ) : lines.length === 0 ? (
        <EmptyState
          icon="success"
          message="Nothing to review."
          action={
            <Link
              href="/app/money/bank"
              data-slot="button"
              className={buttonVariants({ variant: "secondary" })}
            >
              Bank accounts
            </Link>
          }
        />
      ) : (
        <ul aria-label="Lines to review" className="m-0 flex list-none flex-col gap-2 p-0">
          {lines.map((line) => (
            <Line key={line.bank_line_id} line={line} onAct={setPending} />
          ))}
        </ul>
      )}
      {queue.hasNextPage ? (
        <div>
          <Button disabled={queue.isFetchingNextPage} onClick={() => void queue.fetchNextPage()}>
            {queue.isFetchingNextPage ? "Loading" : "Show more"}
          </Button>
        </div>
      ) : null}
      {pending?.kind === "categorize" ? (
        <CategorizeDialog
          line={pending.line}
          separate={pending.separate}
          onClose={() => setPending(null)}
          onDone={done}
        />
      ) : pending?.kind === "separate" ? (
        <Dialog open onOpenChange={(open) => !open && setPending(null)}>
          <DialogContent
            title="Post a second entry?"
            description={`${formatAmount(pending.line.amount, pending.line.currency)} is already in the books once.`}
            size="sm"
            footer={
              <>
                <DialogClose asChild>
                  <Button>Cancel</Button>
                </DialogClose>
                <Button
                  variant="primary"
                  onClick={() =>
                    setPending({ kind: "categorize", line: pending.line, separate: true })
                  }
                >
                  Continue
                </Button>
              </>
            }
          />
        </Dialog>
      ) : pending ? (
        <ConfirmDialog pending={pending} onClose={() => setPending(null)} onDone={done} />
      ) : null}
    </div>
  );
}
