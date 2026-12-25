//! Banking → To review: every statement line still waiting, whatever session it
//! is in. A line whose payment is already in the books, or with a suggestion, is
//! matched after a one-line confirmation; any other is categorized. Setting aside and excluding belong to a reconciliation, so
//! they are offered only for a line in an open one.

import { useMemo, useState } from "react";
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
  EntityPicker,
  Field,
  IconChip,
  InlineError,
  Input,
  PaginationLoadMore,
  Skeleton,
  type PickerItem,
} from "@finops/ui/primitives";

import { usePrimaryBook } from "../../lib/finance";
import {
  invalidateLedgerWrites,
  invalidateMoneyInWrites,
  stale,
  workspaceKeys,
} from "../../lib/query";
import { currentPath, Link, replace, useSearch } from "../../lib/router";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import {
  BulkBar,
  exportRows,
  ListTable,
  ListTools,
  moneyOrder,
  SortReach,
  useListSelection,
  useListView,
  useSortedRows,
  type BulkAction,
  type BulkContext,
  type ListColumn,
} from "../common/list";
import { accountSummaries, listKeys, reviewQueue, type ReviewLine } from "../lists/api";
import { command, failureMessage, resultOf, searchAccounts, succeeded } from "../suite/api";
import { fetchMatch, fetchSession, matchCommitPayload, matchConfirmPayload } from "./bankingLib";
import { CategorizeDialog, useLineBook } from "./CategorizeDialog";
import { EntryRefused } from "./entryWords";

const ALL = "all";

type Pending =
  | { kind: "match"; line: ReviewLine }
  | { kind: "separate"; line: ReviewLine }
  | { kind: "categorize"; line: ReviewLine; separate?: boolean }
  | { kind: "aside"; line: ReviewLine }
  | { kind: "exclude"; line: ReviewLine };

const directionWords = (line: ReviewLine) => (line.direction === "IN" ? "Money in" : "Money out");
const lineName = (line: ReviewLine) =>
  line.payee ?? line.description ?? line.reference ?? "Bank line";

/** Runs one command, keyed by its content so a retry replays it. A list of
 * lines names its attempt as well, so a line that was refused is judged again. */
async function send(
  operation: string,
  payload: JsonRecord,
  bookId?: string | null,
  attempt?: string,
) {
  const key = commandIdempotencyKey(operation, attempt ? { payload, attempt } : payload);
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
async function matchLine(matchId: string, attempt?: string): Promise<void> {
  const match = await fetchMatch(matchId);
  if (!match) throw new Error("That suggestion is gone. Reload and try again.");
  if (match.state === "COMMITTED") return;
  let version: number | null = match.row_version;
  if (match.state === "PROPOSED") {
    const confirmed = await send(
      "recon.match.confirm",
      matchConfirmPayload(matchId, version),
      null,
      attempt,
    );
    const next = resultOf(confirmed).row_version;
    version = typeof next === "number" ? next : null;
  }
  await send("recon.match.commit", matchCommitPayload(matchId, version), null, attempt);
}

/** Points the line at the entry already in the books: nothing is posted. */
const matchEntry = (line: ReviewLine, journalId: string, bookId: string, attempt?: string) =>
  send(
    "banking.line.categorize",
    { bank_line_id: line.bank_line_id, book_id: bookId, match_journal_id: journalId },
    bookId,
    attempt,
  );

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
        await matchEntry(line, recorded.journal_id, bookId!);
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

function LineActions({
  line,
  onAct,
}: {
  line: ReviewLine;
  onAct: (pending: Pending) => void;
}): React.JSX.Element {
  const name = lineName(line);
  return (
    <div className="flex flex-wrap items-center justify-end gap-2">
      {line.recorded_entry ? (
        <Button
          variant="ghost"
          size="compact"
          aria-label={`Not the same payment: ${name}`}
          className="whitespace-normal md:whitespace-nowrap"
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
  );
}

const suggestionOf = (line: ReviewLine): string | null =>
  line.recorded_entry?.label ?? line.suggestion?.label ?? null;
const canMatch = (line: ReviewLine) => line.recorded_entry != null || line.suggestion != null;

function lineColumns(onAct: (pending: Pending) => void): ListColumn<ReviewLine>[] {
  return [
    {
      id: "line",
      label: "Line",
      lead: true,
      sortBy: lineName,
      csv: [
        { label: "Payee", value: (line) => line.payee },
        { label: "Description", value: (line) => line.description },
        { label: "Reference", value: (line) => line.reference },
      ],
      cell: (line) => (
        <span className="flex min-w-0 items-center gap-3">
          <IconChip
            icon={line.direction === "IN" ? "money-in" : "money-out"}
            size="sm"
            className="hidden md:inline-flex"
          />
          <span className="min-w-0 text-base font-medium">{lineName(line)}</span>
        </span>
      ),
    },
    {
      id: "date",
      label: "Date",
      sortBy: (line) => line.booking_date,
      csv: [{ label: "Date", value: (line) => line.booking_date }],
      cell: (line) => <span className="whitespace-nowrap">{shortDate(line.booking_date)}</span>,
    },
    {
      id: "account",
      label: "Bank account",
      sortBy: (line) => line.bank_account_name,
      csv: [{ label: "Bank account", value: (line) => line.bank_account_name }],
      cell: (line) => line.bank_account_name,
    },
    {
      id: "suggestion",
      label: "Suggestion",
      sortBy: suggestionOf,
      csv: [{ label: "Suggestion", value: suggestionOf }],
      cell: (line, place) =>
        line.recorded_entry
          ? `${line.recorded_entry.label} · ${shortDate(line.recorded_entry.accounting_date)}`
          : (line.suggestion?.label ?? (place === "under" ? null : "—")),
    },
    {
      id: "amount",
      label: "Amount",
      numeric: true,
      phone: "end",
      sortBy: (line) => moneyOrder(line.amount, line.currency),
      csv: [
        { label: "Amount", value: (line) => line.amount },
        { label: "Currency", value: (line) => line.currency },
        { label: "Direction", value: directionWords },
      ],
      cell: (line) => (
        <>
          <span className="block font-medium">{formatAmount(line.amount, line.currency)}</span>
          <span className="block text-xs text-text-3">{directionWords(line)}</span>
        </>
      ),
    },
    {
      id: "actions",
      label: "Actions",
      controls: true,
      cell: (line) => <LineActions line={line} onAct={onAct} />,
    },
  ];
}

/** What can be done with many lines at once. Each line is its own command, in
 * the books of its open reconciliation or else the primary ones. */
function useLineActions(): BulkAction<ReviewLine>[] {
  const book = usePrimaryBook();
  const [account, setAccount] = useState<PickerItem | null>(null);
  const bookOf = async (line: ReviewLine): Promise<string> => {
    const id = line.open_session_id
      ? (await fetchSession(line.open_session_id))?.book_id
      : book.data;
    if (!id) throw new Error("The books for this line could not be read.");
    return id;
  };
  const resolve = (operation: string) => (line: ReviewLine, context: BulkContext) =>
    send(
      operation,
      {
        session_id: line.open_session_id!,
        bank_line_id: line.bank_line_id,
        reason: context.reason || null,
      },
      null,
      context.attempt,
    );
  return [
    {
      id: "match",
      label: "Match",
      done: "matched",
      consequence: "Each to its own suggestion.",
      applies: canMatch,
      run: async (line, { attempt }) => {
        if (line.recorded_entry) {
          await matchEntry(line, line.recorded_entry.journal_id, await bookOf(line), attempt);
        } else await matchLine(line.suggestion!.match_id, attempt);
      },
    },
    {
      id: "categorize",
      label: "Categorize",
      done: "posted",
      applies: (line) => !canMatch(line),
      missing: account ? null : "Choose an account.",
      fields: (
        <Field label="Account" required>
          {(control) => (
            <EntityPicker<PickerItem>
              {...control}
              value={account}
              onChange={setAccount}
              search={async (q, signal) => {
                const found = await searchAccounts(
                  { q: q || undefined, limit: 25 },
                  { signal },
                  book.data,
                );
                return found.items
                  .filter((a) => a.is_active)
                  .map((a) => ({ id: a.id, label: a.account_name, detail: a.account_number }));
              }}
              placeholder="Choose an account"
              searchPlaceholder="Search accounts"
              emptyText="No accounts found"
            />
          )}
        </Field>
      ),
      run: async (line, { attempt }) => {
        const bookId = await bookOf(line);
        await send(
          "banking.line.categorize",
          {
            bank_line_id: line.bank_line_id,
            book_id: bookId,
            account_id: account!.id,
            memo: lineName(line).slice(0, 255),
          },
          bookId,
          attempt,
        );
      },
    },
    {
      id: "aside",
      label: "Set aside",
      done: "set aside",
      applies: (line) => line.open_session_id != null,
      run: resolve("recon.line.park"),
    },
    {
      id: "exclude",
      label: "Exclude",
      done: "excluded",
      danger: true,
      reason: { required: true },
      applies: (line) => line.open_session_id != null,
      run: resolve("recon.line.ignore"),
    },
  ];
}

const lineId = (line: ReviewLine) => line.bank_line_id;
const lineTitle = (line: ReviewLine) => `${lineName(line)} ${shortDate(line.booking_date)}`;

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
  const loaded = useMemo(() => queue.data?.pages.flatMap((page) => page.items) ?? [], [queue.data]);
  const chooseAccount = (next: string) =>
    replace(next === ALL ? currentPath() : `${currentPath()}?account=${encodeURIComponent(next)}`);
  const view = useListView<ReviewLine>({
    list: "bank-review",
    columns: lineColumns(setPending),
    filters: { account: account === ALL ? "" : account },
    onFilters: (filters) => chooseAccount(filters.account || ALL),
  });
  const { rows: lines, loadingAll, partial } = useSortedRows(view, loaded, queue);
  const selection = useListSelection(lines.map(lineId));
  const actions = useLineActions();
  // A filter is offered only when there is more than one place to look.
  const waiting = (summaries.data ?? []).filter(
    (s) => s.to_review_count > 0 || s.bank_account_id === account,
  );

  const refresh = () =>
    void Promise.all([
      queryClient.invalidateQueries({ queryKey: workspaceKeys.banking(tenant) }),
      queryClient.invalidateQueries({ queryKey: [...workspaceKeys.tenant(tenant), "money-out"] }),
      invalidateLedgerWrites(queryClient, tenant),
      invalidateMoneyInWrites(queryClient, tenant),
    ]);
  const done = () => {
    setPending(null);
    refresh();
  };

  return (
    <div className="mx-auto flex w-full max-w-app flex-col gap-4">
      <PageHeader
        title="To review"
        actions={<ListTools view={view} rows={lines} file="bank-lines" />}
      />
      {waiting.length > 1 ? (
        <ChoiceTiles<string>
          layout="bar"
          label="Bank account"
          value={account}
          onChange={chooseAccount}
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
        <ListTable
          label="Lines to review"
          view={view}
          rows={lines}
          rowId={lineId}
          rowName={lineTitle}
          selection={selection}
          busy={loadingAll}
        />
      )}
      <PaginationLoadMore
        hasMore={queue.hasNextPage}
        pending={queue.isFetchingNextPage || loadingAll}
        onLoadMore={() => void queue.fetchNextPage()}
        label="Show more"
      />
      {partial ? <SortReach count={lines.length} /> : null}
      <BulkBar
        rows={lines}
        selection={selection}
        rowId={lineId}
        rowName={lineTitle}
        noun={{ one: "line", many: "lines" }}
        actions={actions}
        onExport={(chosen) => exportRows("bank-lines", view.visible, chosen)}
        onDone={refresh}
      />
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
