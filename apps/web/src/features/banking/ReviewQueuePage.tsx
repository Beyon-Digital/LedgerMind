//! Banking → To review: every statement line still waiting, whatever session it
//! is in. A line whose payment is already in the books, or with a suggestion, is
//! matched after a one-line confirmation; one a bank rule covers is accepted with
//! one click; any other is categorized. Setting aside and excluding belong to a reconciliation, so
//! they are offered only for a line in an open one.

import { useMemo, useState } from "react";
import { useInfiniteQuery, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Check, MoreHorizontal } from "@finops/ui/icons";
import {
  BANK_LINE_SORTS,
  formatAmount,
  sortParams,
  type PaymentSuggestion,
} from "@finops/api-client";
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

import { wasRefused } from "../../lib/attempt";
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
  inWords,
  keepWhileSorting,
  ListTable,
  ListTools,
  SortReach,
  useListOrder,
  useListSelection,
  useListView,
  useSortedRows,
  type BulkAction,
  type BulkContext,
  type BulkOutcome,
  type ListColumn,
} from "../common/list";
import { runKeys } from "../payment-runs/parts";
import { accountSummaries, listKeys, reviewQueue, type ReviewLine } from "../lists/api";
import { resultOf, searchAccounts } from "../suite/api";
import { fetchMatch, fetchSession, matchCommitPayload, matchConfirmPayload } from "./bankingLib";
import { CategorizeDialog, useLineBook } from "./CategorizeDialog";
import { refusalWords } from "./entryWords";
import { applyPayload, listRules, ruleKeys, type RuleSuggestion } from "./rules/api";
import { send } from "./send";

const ALL = "all";

type Pending =
  | { kind: "match"; line: ReviewLine }
  | { kind: "payment"; line: ReviewLine }
  | { kind: "separate"; line: ReviewLine }
  | { kind: "categorize"; line: ReviewLine; separate?: boolean }
  | { kind: "aside"; line: ReviewLine }
  | { kind: "exclude"; line: ReviewLine };

const directionWords = (line: ReviewLine) => (line.direction === "IN" ? "Money in" : "Money out");
const lineName = (line: ReviewLine) =>
  line.payee ?? line.description ?? line.reference ?? "Bank line";

/** Confirm then commit the suggested match, from whichever step it has reached. */
async function matchLine(matchId: string, attempt: string): Promise<void> {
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
const matchEntry = (line: ReviewLine, journalId: string, bookId: string, attempt: string) =>
  send(
    "banking.line.categorize",
    { bank_line_id: line.bank_line_id, book_id: bookId, match_journal_id: journalId },
    bookId,
    attempt,
  );

/** The exported payment this line most likely is. A payment is recorded only
 * from here, when the bank shows it. */
const paymentOf = (line: ReviewLine): PaymentSuggestion | null =>
  line.recorded_entry ? null : (line.payment_suggestions?.[0] ?? null);

const paymentLabel = (payment: PaymentSuggestion): string =>
  `Payment to ${payment.party_name} · ${shortDate(payment.pay_date)}`;

const confirmPayment = (
  line: ReviewLine,
  payment: PaymentSuggestion,
  bookId: string,
  attempt: string,
) =>
  send(
    "banking.line.categorize",
    {
      bank_line_id: line.bank_line_id,
      book_id: bookId,
      payment_run_line_id: payment.payment_run_line_id,
    },
    bookId,
    attempt,
  );

/** The bank rule to go by: only for a line nothing in the books explains. */
const ruleOf = (line: ReviewLine): (RuleSuggestion & { rule_id: string }) | null => {
  const rule =
    line.recorded_entry || line.suggestion || paymentOf(line) ? null : line.rule_suggestion;
  return rule?.rule_id ? { ...rule, rule_id: rule.rule_id } : null;
};

/** Categorises lines by their own rules, in one command: at most 100 lines of
 * one set of books. The command succeeds even when it refuses some of them, so
 * each line's answer is read. */
async function applyRules(
  lines: readonly ReviewLine[],
  bookId: string,
  attempt: string,
): Promise<BulkOutcome[]> {
  const result = await send(
    "banking.rule.apply",
    applyPayload(
      bookId,
      lines.map((line) => ({ bank_line_id: line.bank_line_id, rule: ruleOf(line)! })),
    ),
    bookId,
    attempt,
  );
  const answers = resultOf(result).lines;
  return (Array.isArray(answers) ? answers : []).map((answer) => ({
    id: String(answer.bank_line_id),
    error:
      answer.outcome === "REFUSED"
        ? refusalWords(String(answer.reason ?? ""), inWords(String(answer.reason ?? "Refused")))
        : null,
  }));
}

/** One click: the line goes where its rule says. */
function AcceptRule({ line, onDone }: { line: ReviewLine; onDone: () => void }) {
  const { bookId } = useLineBook(line);
  const [attempt, setAttempt] = useState(() => globalThis.crypto.randomUUID());
  const accept = useMutation({
    mutationFn: async () => {
      const [outcome] = await applyRules([line], bookId!, attempt);
      // An answer was recorded under this key, so the next click asks anew.
      setAttempt(globalThis.crypto.randomUUID());
      if (!outcome) throw new Error("No answer for this one. Check it.");
      if (outcome.error) throw new Error(outcome.error);
    },
    meta: { success: "Posted" },
    onSuccess: onDone,
  });
  return (
    <>
      {accept.isError ? (
        <span role="alert" className="text-sm text-danger">
          {queryError(accept.error)}
        </span>
      ) : null}
      <Button
        size="compact"
        aria-label={`Accept ${ruleOf(line)!.name} for ${lineName(line)}`}
        pending={accept.isPending}
        disabled={!bookId}
        onClick={() => accept.mutate()}
      >
        <Check aria-hidden="true" />
        Accept
      </Button>
    </>
  );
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
  const payment = paymentOf(line);
  const words = {
    payment: {
      title: "Is this the payment?",
      description: payment ? `${money} · ${paymentLabel(payment)}. It is recorded as paid.` : money,
      confirm: "Confirm payment",
      done: "Payment confirmed",
    },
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
  // This dialog's own mark: a line set aside, put back and set aside again is
  // three acts, not the first one answered twice.
  const [attempt, setAttempt] = useState(() => globalThis.crypto.randomUUID());
  const run = useMutation({
    mutationFn: async () => {
      if (recorded) {
        await matchEntry(line, recorded.journal_id, bookId!, attempt);
        return;
      }
      if (kind === "payment") {
        await confirmPayment(line, payment!, bookId!, attempt);
        return;
      }
      if (kind === "match") {
        await matchLine(line.suggestion!.match_id, attempt);
        return;
      }
      await send(
        kind === "aside" ? "recon.line.park" : "recon.line.ignore",
        {
          session_id: line.open_session_id!,
          bank_line_id: line.bank_line_id,
          reason: reason.trim() || null,
        },
        null,
        attempt,
      );
    },
    meta: { success: words.done },
    onSuccess: onDone,
    onError: (error) => {
      if (wasRefused(error)) setAttempt(globalThis.crypto.randomUUID());
    },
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
              disabled={(recorded != null || kind === "payment") && !bookId}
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
  onDone,
}: {
  line: ReviewLine;
  onAct: (pending: Pending) => void;
  onDone: () => void;
}): React.JSX.Element {
  const name = lineName(line);
  const ruled = ruleOf(line) !== null;
  return (
    <div className="flex flex-wrap items-center gap-2 md:justify-end">
      {line.recorded_entry || paymentOf(line) ? (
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
      {paymentOf(line) ? (
        <Button
          size="compact"
          aria-label={`Confirm payment ${name}`}
          onClick={() => onAct({ kind: "payment", line })}
        >
          <Check aria-hidden="true" />
          Confirm payment
        </Button>
      ) : line.recorded_entry || line.suggestion ? (
        <Button
          size="compact"
          aria-label={`Match ${name}`}
          onClick={() => onAct({ kind: "match", line })}
        >
          <Check aria-hidden="true" />
          Match
        </Button>
      ) : ruled ? (
        <AcceptRule line={line} onDone={onDone} />
      ) : (
        <Button
          size="compact"
          aria-label={`Categorize ${name}`}
          onClick={() => onAct({ kind: "categorize", line })}
        >
          Categorize
        </Button>
      )}
      {line.open_session_id || ruled ? (
        <DropdownMenu modal={false}>
          <DropdownMenuTrigger asChild>
            <Button variant="ghost" size="icon" aria-label={`More for ${name}`}>
              <MoreHorizontal aria-hidden="true" />
            </Button>
          </DropdownMenuTrigger>
          <DropdownMenuContent align="end">
            {ruled || (line.suggestion && !line.recorded_entry) ? (
              <DropdownMenuItem onSelect={() => onAct({ kind: "categorize", line })}>
                Categorize
              </DropdownMenuItem>
            ) : null}
            {line.open_session_id ? (
              <>
                <DropdownMenuItem onSelect={() => onAct({ kind: "aside", line })}>
                  Set aside
                </DropdownMenuItem>
                <DropdownMenuItem onSelect={() => onAct({ kind: "exclude", line })}>
                  Exclude
                </DropdownMenuItem>
              </>
            ) : null}
          </DropdownMenuContent>
        </DropdownMenu>
      ) : null}
    </div>
  );
}

const canMatch = (line: ReviewLine) =>
  paymentOf(line) === null && (line.recorded_entry != null || line.suggestion != null);

function lineColumns(
  onAct: (pending: Pending) => void,
  onDone: () => void,
  /** The account a rule posts to, by rule. */
  ruleAccounts: ReadonlyMap<string, string>,
): ListColumn<ReviewLine>[] {
  const suggestionOf = (line: ReviewLine): string | null => {
    const rule = ruleOf(line);
    const payment = paymentOf(line);
    return (
      line.recorded_entry?.label ??
      (payment ? paymentLabel(payment) : null) ??
      line.suggestion?.label ??
      (rule ? [rule.name, ruleAccounts.get(rule.rule_id)].filter(Boolean).join(" · ") : null)
    );
  };
  return [
    {
      id: "line",
      label: "Line",
      lead: true,
      sortBy: "server",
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
      sortBy: "server",
      csv: [{ label: "Date", value: (line) => line.booking_date }],
      cell: (line) => <span className="whitespace-nowrap">{shortDate(line.booking_date)}</span>,
    },
    {
      id: "account",
      label: "Bank account",
      sortBy: "server",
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
          : (suggestionOf(line) ?? (place === "under" ? null : "—")),
    },
    {
      id: "amount",
      label: "Amount",
      numeric: true,
      phone: "end",
      sortBy: "server",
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
      cell: (line) => <LineActions line={line} onAct={onAct} onDone={onDone} />,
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
      id: "payment",
      label: "Confirm",
      done: "confirmed",
      consequence: "Each is recorded as the payment beside it.",
      applies: (line) => paymentOf(line) !== null,
      run: async (line, { attempt }) =>
        confirmPayment(line, paymentOf(line)!, await bookOf(line), attempt),
    },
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
      id: "rule",
      label: "Accept",
      done: "posted",
      consequence: "Each goes where its own rule says.",
      applies: (line) => ruleOf(line) !== null,
      runBatch: async (lines, { attempt }) => {
        // A command posts in one set of books. Almost always there is one.
        const byBook = new Map<string, ReviewLine[]>();
        for (const line of lines) {
          const id = await bookOf(line);
          byBook.set(id, [...(byBook.get(id) ?? []), line]);
        }
        const outcomes: BulkOutcome[] = [];
        for (const [bookId, group] of byBook) {
          try {
            outcomes.push(...(await applyRules(group, bookId, attempt)));
          } catch (error) {
            // What already posted in other books keeps its answer.
            if (outcomes.length === 0) throw error;
            const why = inWords(error);
            outcomes.push(...group.map((line) => ({ id: line.bank_line_id, error: why })));
          }
        }
        return outcomes;
      },
    },
    {
      id: "categorize",
      label: "Categorize",
      done: "posted",
      applies: (line) => !canMatch(line) && paymentOf(line) === null,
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
  const sorting = useListOrder();
  const order = sortParams(BANK_LINE_SORTS, sorting[0]);
  const key = [...listKeys.reviewQueue(tenant), account, order];
  const queue = useInfiniteQuery({
    queryKey: key,
    placeholderData: keepWhileSorting(key),
    staleTime: stale.feed,
    initialPageParam: undefined as string | undefined,
    queryFn: ({ pageParam, signal }) =>
      reviewQueue(
        {
          bank_account_id: account === ALL ? undefined : account,
          cursor: pageParam,
          limit: 50,
          ...order,
        },
        { signal },
      ),
    getNextPageParam: (last) => last.next_cursor ?? undefined,
  });
  const loaded = useMemo(() => queue.data?.pages.flatMap((page) => page.items) ?? [], [queue.data]);
  const chooseAccount = (next: string) =>
    replace(next === ALL ? currentPath() : `${currentPath()}?account=${encodeURIComponent(next)}`);
  const refresh = () =>
    void Promise.all([
      queryClient.invalidateQueries({ queryKey: workspaceKeys.banking(tenant) }),
      queryClient.invalidateQueries({ queryKey: [...workspaceKeys.tenant(tenant), "money-out"] }),
      queryClient.invalidateQueries({ queryKey: runKeys.all(tenant) }),
      invalidateLedgerWrites(queryClient, tenant),
      invalidateMoneyInWrites(queryClient, tenant),
    ]);
  // A suggestion names its rule's account by id; the rules know its name.
  const rules = useQuery({
    queryKey: ruleKeys.list(tenant, "ACTIVE"),
    staleTime: stale.feed,
    enabled: loaded.some((line) => ruleOf(line) !== null),
    queryFn: ({ signal }) => listRules("ACTIVE", { signal }),
  });
  const ruleAccounts = new Map(
    (rules.data ?? []).map((rule) => [rule.rule_id, rule.account_name ?? ""]),
  );
  const view = useListView<ReviewLine>({
    list: "bank-review",
    order: sorting,
    columns: lineColumns(setPending, refresh, ruleAccounts),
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
          busy={loadingAll || queue.isPlaceholderData}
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
            description={
              paymentOf(pending.line)
                ? `An exported payment has this amount: ${paymentLabel(paymentOf(pending.line)!)}.`
                : `${formatAmount(pending.line.amount, pending.line.currency)} is already in the books once.`
            }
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
