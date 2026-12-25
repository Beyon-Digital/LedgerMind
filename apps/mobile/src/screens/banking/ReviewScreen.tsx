//! Banking, To review (requirements 4.2, 4.3): every line awaiting review across
//! statement sessions. A line whose payment is already in the books is matched
//! to that entry; a suggested match is confirmed with the reconciliation
//! commands; any other line is categorized to an account.

import React, { useRef, useState } from "react";
import { View } from "react-native";
import { useLocalSearchParams, useRouter } from "expo-router";
import {
  useInfiniteQuery,
  useMutation,
  useQuery,
  useQueryClient,
} from "@tanstack/react-query";
import { formatAmount } from "@finops/api-client";
import {
  Button,
  Card,
  EmptyState,
  ErrorState,
  FilterChips,
  IconChip,
  MoneyText,
  Notice,
  NText,
  RowSkeleton,
  useTheme,
  PaginationLoadMore,
} from "@finops/ui-native";

import { ScreenShell } from "../../components/shell";
import { attemptKey } from "../../lib/attempt-key";
import { usePrimaryBook } from "../../lib/finance";
import { fetchMatch, matchNeedsDecision } from "../../lib/payments";
import { invalidateLedgerWrites, stale, workspaceKeys } from "../../lib/query";
import {
  CommandRefused,
  acceptRule,
  confirmSuggestedMatch,
  matchRecordedEntry,
  oneStepRefusal,
  reviewQueue,
  ruleAccounts,
  ruleOf,
  type ReviewLine,
} from "../../lib/standard";
import { useBankSummaries } from "../../lib/standard-hooks";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { CategorizeSheet, lineTitle } from "./CategorizeSheet";
import { RefusalNotice } from "./RefusalNotice";

function LineCard({
  line,
  bookId,
  ruleAccount,
  onCategorize,
}: {
  line: ReviewLine;
  bookId: string | null;
  /** The name of the account this line's rule posts to. */
  ruleAccount: string | undefined;
  onCategorize: () => void;
}): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const key = useRef<string | null>(null);
  const out = line.direction === "OUT";
  const title = lineTitle(line);
  const suggestion = line.suggestion;
  const recorded = line.recorded_entry ?? null;
  const matchKey = useRef<string | null>(null);
  const name = `${title}, ${formatAmount(line.amount, line.currency)}`;

  const confirm = useMutation({
    meta: { success: "Match confirmed" },
    mutationFn: async () => {
      if (!suggestion || !bookId) throw new Error("No book to post to.");
      const match = await fetchMatch(suggestion.match_id);
      if (!match || !matchNeedsDecision(match.state))
        throw new Error("This match was already decided.");
      key.current ??= attemptKey("recon.match");
      await confirmSuggestedMatch(
        {
          match_id: suggestion.match_id,
          state: match.state,
          row_version: match.row_version,
        },
        bookId,
        key.current,
      );
    },
    onSuccess: () =>
      Promise.all([
        client.invalidateQueries({ queryKey: workspaceKeys.banking(tenant) }),
        invalidateLedgerWrites(client, tenant),
      ]),
    onError: (error) => {
      if (error instanceof CommandRefused) key.current = null;
    },
  });

  const match = useMutation({
    meta: { success: "Matched" },
    mutationFn: async () => {
      if (!recorded || !bookId) throw new Error("No book to match in.");
      matchKey.current ??= attemptKey("banking.line.categorize");
      await matchRecordedEntry(
        {
          bank_line_id: line.bank_line_id,
          book_id: bookId,
          match_journal_id: recorded.journal_id,
        },
        matchKey.current,
      );
    },
    onSuccess: () =>
      Promise.all([
        client.invalidateQueries({ queryKey: workspaceKeys.banking(tenant) }),
        invalidateLedgerWrites(client, tenant),
      ]),
    onError: (error) => {
      if (error instanceof CommandRefused) matchKey.current = null;
      if (oneStepRefusal(error) === "unmatchable")
        void client.invalidateQueries({
          queryKey: workspaceKeys.banking(tenant),
        });
    },
  });
  const rule = ruleOf(line);
  const ruleKey = useRef<string | null>(null);
  const accept = useMutation({
    meta: { success: "Posted" },
    mutationFn: async () => {
      if (!bookId) throw new Error("No book to post to.");
      ruleKey.current ??= attemptKey("banking.rule.apply");
      await acceptRule(line, bookId, ruleKey.current);
    },
    onSuccess: () =>
      Promise.all([
        client.invalidateQueries({ queryKey: workspaceKeys.banking(tenant) }),
        invalidateLedgerWrites(client, tenant),
      ]),
    onError: (error) => {
      if (error instanceof CommandRefused) ruleKey.current = null;
    },
  });
  const busy = confirm.isPending || match.isPending || accept.isPending;

  return (
    <Card>
      <View style={{ gap: 10 }}>
        <View
          style={{ flexDirection: "row", gap: 12, alignItems: "flex-start" }}
        >
          <IconChip icon={out ? "money-out" : "money-in"} />
          <View style={{ flex: 1, minWidth: 0, gap: 2 }}>
            <NText variant="strong" color={colors.textPrimary}>
              {title}
            </NText>
            <NText variant="small" color={colors.textTertiary}>
              {`${shortDate(line.booking_date)} · ${line.bank_account_name}`}
            </NText>
          </View>
          <View style={{ alignItems: "flex-end", gap: 2 }}>
            <MoneyText
              variant="strong"
              amount={formatAmount(line.amount, line.currency)}
            />
            <NText variant="small" color={colors.textSecondary}>
              {out ? "Money out" : "Money in"}
            </NText>
          </View>
        </View>
        {recorded ? (
          <NText variant="label" color={colors.textSecondary}>
            {`Already in the books: ${recorded.label} · ${shortDate(recorded.accounting_date)}`}
          </NText>
        ) : null}
        {suggestion ? (
          <NText variant="label" color={colors.textSecondary}>
            {`Suggested match: ${suggestion.label}`}
          </NText>
        ) : null}
        {rule ? (
          <NText variant="label" color={colors.textSecondary}>
            {`Rule: ${[rule.name, ruleAccount].filter(Boolean).join(" · ")}`}
          </NText>
        ) : null}
        {accept.error ? <RefusalNotice error={accept.error} /> : null}
        {confirm.error ? (
          <Notice tone="danger">{queryError(confirm.error)}</Notice>
        ) : null}
        {match.error ? <RefusalNotice error={match.error} /> : null}
        <View style={{ flexDirection: "row", flexWrap: "wrap", gap: 8 }}>
          {recorded ? (
            <Button
              icon="check"
              loading={match.isPending}
              disabled={busy || !bookId}
              accessibilityLabel={`Match: ${name}`}
              onPress={() => match.mutate()}
            >
              Match
            </Button>
          ) : null}
          {suggestion ? (
            <Button
              variant={recorded ? "secondary" : "primary"}
              icon="check"
              loading={confirm.isPending}
              disabled={busy || !bookId}
              accessibilityLabel={`Confirm match: ${name}`}
              onPress={() => confirm.mutate()}
            >
              Confirm
            </Button>
          ) : null}
          {rule ? (
            <Button
              icon="check"
              loading={accept.isPending}
              disabled={busy || !bookId}
              accessibilityLabel={`Accept ${rule.name}: ${name}`}
              onPress={() => accept.mutate()}
            >
              Accept
            </Button>
          ) : null}
          <Button
            variant="secondary"
            disabled={busy || !bookId}
            accessibilityLabel={`${recorded ? "Not the same payment" : "Categorize"}: ${name}`}
            onPress={onCategorize}
          >
            {recorded ? "Not the same payment" : "Categorize"}
          </Button>
          {line.open_session_id ? (
            <Button
              variant="ghost"
              accessibilityLabel={`Set aside or exclude: ${name}`}
              onPress={() =>
                router.push(
                  `/banking/match?session=${line.open_session_id}&line=${line.bank_line_id}` as never,
                )
              }
            >
              More
            </Button>
          ) : null}
        </View>
      </View>
    </Card>
  );
}

export function ReviewScreen(): React.JSX.Element {
  const router = useRouter();
  const params = useLocalSearchParams<{ bank_account_id?: string }>();
  const tenant = useActiveTenant();
  const book = usePrimaryBook();
  const bookId = book.data ?? null;
  const accounts = useBankSummaries();
  const [accountId, setAccountId] = useState(params.bank_account_id ?? "");
  const [categorizing, setCategorizing] = useState<ReviewLine | null>(null);
  const queue = useInfiniteQuery({
    queryKey: [
      ...workspaceKeys.banking(tenant),
      "review-queue",
      bookId,
      accountId,
    ],
    staleTime: stale.overview,
    enabled: book.data !== undefined,
    queryFn: ({ pageParam, signal }) =>
      reviewQueue(
        { bankAccountId: accountId || null, cursor: pageParam || null },
        bookId,
        { signal },
      ),
    initialPageParam: "",
    getNextPageParam: (last) => last.next_cursor ?? undefined,
  });
  const lines = queue.data?.pages.flatMap((page) => page.items) ?? [];
  const summaries = accounts.data ?? [];
  // A suggestion names its account by id; the rules know its name.
  const rules = useQuery({
    queryKey: [...workspaceKeys.banking(tenant), "rule-accounts"],
    staleTime: stale.accounts,
    enabled: lines.some((line) => ruleOf(line) !== null),
    queryFn: ({ signal }) => ruleAccounts({ signal }),
  });

  return (
    <ScreenShell
      route="/banking/review"
      title="To review"
      headerAction={{
        icon: "link",
        label: "Reconcile",
        onPress: () => router.push("/banking/session" as never),
      }}
    >
      {summaries.length > 1 ? (
        <FilterChips
          value={accountId}
          onChange={setAccountId}
          options={[
            { value: "", label: "All accounts", icon: "bank" },
            ...summaries.map((a) => ({
              value: a.bank_account_id,
              label: a.display_name,
              icon: "bank" as const,
              details: [`${a.to_review_count} to review`],
            })),
          ]}
        />
      ) : null}
      {queue.isError ? (
        <ErrorState
          title="Couldn’t load the lines to review"
          body={queryError(queue.error)}
          onRetry={() => void queue.refetch()}
        />
      ) : queue.isLoading || book.isLoading ? (
        <View accessibilityLabel="Loading lines to review">
          <RowSkeleton />
          <RowSkeleton />
        </View>
      ) : lines.length === 0 ? (
        <EmptyState icon="check" title="Nothing to review" />
      ) : (
        <>
          {lines.map((line) => (
            <LineCard
              key={line.bank_line_id}
              line={line}
              bookId={bookId}
              ruleAccount={rules.data?.[ruleOf(line)?.rule_id ?? ""]}
              onCategorize={() => setCategorizing(line)}
            />
          ))}
          <PaginationLoadMore
            hasMore={queue.hasNextPage}
            pending={queue.isFetchingNextPage}
            onLoadMore={() => void queue.fetchNextPage()}
            label="Show more"
          />
        </>
      )}
      {categorizing && bookId ? (
        <CategorizeSheet
          key={categorizing.bank_line_id}
          line={categorizing}
          separate={!!categorizing.recorded_entry}
          bookId={bookId}
          fundingAccountId={
            summaries.find(
              (a) => a.bank_account_id === categorizing.bank_account_id,
            )?.funding_account_id ?? null
          }
          onClose={() => setCategorizing(null)}
        />
      ) : null}
    </ScreenShell>
  );
}
