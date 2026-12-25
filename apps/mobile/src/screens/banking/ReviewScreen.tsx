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
  Beside,
} from "@finops/ui-native";

import { ScreenShell } from "../../components/shell";
import { answered, attemptKey, useEntryKey } from "../../lib/attempt-key";
import { confirmPayment } from "../../lib/payment-confirm";
import { usePrimaryBook } from "../../lib/finance";
import {
  NOTHING_SAID,
  creditOutcome,
  purchaseRefusal,
  useCreditPreview,
  type Bought,
} from "../../lib/purchase-facts";
import { fetchMatch, matchNeedsDecision } from "../../lib/payments";
import { invalidateLedgerWrites, stale, workspaceKeys } from "../../lib/query";
import {
  acceptRule,
  confirmSuggestedMatch,
  matchRecordedEntry,
  oneStepRefusal,
  reviewQueue,
  ruleOutcomes,
  paymentOf,
  ruleOf,
  type ReviewLine,
  type RuleOutcome,
} from "../../lib/standard";
import { useBankSummaries } from "../../lib/standard-hooks";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { CategorizeSheet, lineTitle } from "./CategorizeSheet";
import { RefusalNotice } from "./RefusalNotice";
import { BANK_LINE_SORTS, type BankLineSort } from "@finops/api-client";
import { OrderPicker } from "../../components/order-picker";
import { BANK_LINE_ORDERS, useListOrder } from "../../lib/list-order";

function LineCard({
  line,
  bookId,
  ruled,
  reading,
  onCategorize,
}: {
  line: ReviewLine;
  bookId: string | null;
  /** Where this line's rule sends it. */
  ruled: RuleOutcome | undefined;
  /** Still reading the rules, so what this one says is not known yet. */
  reading: boolean;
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
      if (answered(error)) key.current = null;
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
      if (answered(error)) matchKey.current = null;
      if (oneStepRefusal(error) === "unmatchable")
        void client.invalidateQueries({
          queryKey: workspaceKeys.banking(tenant),
        });
    },
  });
  const payment = paymentOf(line);
  const paymentEntry = useEntryKey("payment-run-confirm");
  const pay = useMutation({
    meta: { success: "Payment recorded" },
    mutationFn: async () => {
      if (!payment || !bookId) throw new Error("No book to record in.");
      await confirmPayment(
        {
          bank_line_id: line.bank_line_id,
          book_id: bookId,
          payment_run_line_id: payment.payment_run_line_id,
        },
        paymentEntry.key(),
      );
    },
    onSuccess: () => {
      paymentEntry.settle();
      return Promise.all([
        client.invalidateQueries({ queryKey: workspaceKeys.banking(tenant) }),
        invalidateLedgerWrites(client, tenant),
      ]);
    },
    onError: (error) => paymentEntry.settle(error),
  });
  const rule = ruleOf(line);
  // What the rule says was bought decides whether its GST is claimed.
  const bought: Bought =
    rule && out && ruled?.tax_code
      ? {
          taxCode: ruled.tax_code,
          itemId: ruled.catalog_item_id ?? "",
          code: ruled.hsn_sac ?? "",
          answer: null,
        }
      : NOTHING_SAID;
  const credit = useCreditPreview(
    { kind: "line", bankLineId: line.bank_line_id },
    bought,
    ruled?.party_id ?? "",
  );
  const outcome = credit.data
    ? creditOutcome(credit.data, bought, "GST")
    : null;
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
      if (answered(error)) ruleKey.current = null;
    },
  });
  const busy =
    confirm.isPending || match.isPending || accept.isPending || pay.isPending;

  return (
    <Card>
      <View style={{ gap: 10 }}>
        <View
          style={{ flexDirection: "row", gap: 12, alignItems: "flex-start" }}
        >
          <IconChip icon={out ? "money-out" : "money-in"} />
          <Beside
            end={
              <>
                <MoneyText
                  variant="strong"
                  amount={formatAmount(line.amount, line.currency)}
                />
                <NText variant="small" color={colors.textSecondary}>
                  {out ? "Money out" : "Money in"}
                </NText>
              </>
            }
          >
            <NText variant="strong" color={colors.textPrimary}>
              {title}
            </NText>
            <NText variant="small" color={colors.textTertiary}>
              {`${shortDate(line.booking_date)} · ${line.bank_account_name}`}
            </NText>
          </Beside>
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
        {payment ? (
          <NText variant="label" color={colors.textSecondary}>
            {`Your payment to ${payment.party_name} · ${shortDate(payment.pay_date)}`}
          </NText>
        ) : null}
        {pay.error ? <RefusalNotice error={pay.error} /> : null}
        {rule ? (
          <NText variant="label" color={colors.textSecondary}>
            {`Rule: ${[rule.name, ruled?.account_name].filter(Boolean).join(" · ")}`}
          </NText>
        ) : null}
        {outcome ? (
          <NText
            variant="small"
            color={
              outcome.undecided ? colors.warningDefault : colors.textSecondary
            }
          >
            {`${outcome.tax.label} ${formatAmount(outcome.tax.amount, line.currency)}. ${outcome.undecided ? "Added to the cost: the rule doesn’t say enough about what was bought." : outcome.why}`}
          </NText>
        ) : credit.error ? (
          <NText variant="small" color={colors.warningDefault}>
            {purchaseRefusal(credit.error) ?? "Couldn’t work out its GST."}
          </NText>
        ) : null}
        {accept.error ? <RefusalNotice error={accept.error} /> : null}
        {confirm.error ? (
          <Notice tone="danger">{queryError(confirm.error)}</Notice>
        ) : null}
        {match.error ? <RefusalNotice error={match.error} /> : null}
        <View style={{ flexDirection: "row", flexWrap: "wrap", gap: 8 }}>
          {payment ? (
            <Button
              icon="check"
              loading={pay.isPending}
              disabled={busy || !bookId}
              accessibilityLabel={`Record payment to ${payment.party_name}: ${name}`}
              onPress={() => pay.mutate()}
            >
              Record payment
            </Button>
          ) : null}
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
              disabled={busy || !bookId || reading || credit.pending}
              accessibilityLabel={`Accept ${rule.name}: ${name}`}
              onPress={() => accept.mutate()}
            >
              Accept
            </Button>
          ) : null}
          <Button
            variant="secondary"
            disabled={busy || !bookId}
            accessibilityLabel={`${recorded || payment ? "Not the same payment" : "Categorize"}: ${name}`}
            onPress={onCategorize}
          >
            {recorded || payment ? "Not the same payment" : "Categorize"}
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
  const ordering = useListOrder<BankLineSort>(
    BANK_LINE_SORTS,
    BANK_LINE_ORDERS,
  );
  const queue = useInfiniteQuery({
    queryKey: [
      ...workspaceKeys.banking(tenant),
      "review-queue",
      bookId,
      accountId,
      ordering.params,
    ],
    staleTime: stale.overview,
    enabled: book.data !== undefined,
    queryFn: ({ pageParam, signal }) =>
      reviewQueue(
        {
          bankAccountId: accountId || null,
          ...ordering.params,
          cursor: pageParam || null,
        },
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
    // Read again when a rule changed since.
    queryKey: [
      ...workspaceKeys.banking(tenant),
      "rule-outcomes",
      [
        ...new Set(
          lines.flatMap((line) => {
            const rule = ruleOf(line);
            return rule ? [`${rule.rule_id}:${rule.row_version}`] : [];
          }),
        ),
      ].sort(),
    ],
    staleTime: stale.accounts,
    enabled: lines.some((line) => ruleOf(line) !== null),
    queryFn: ({ signal }) => ruleOutcomes({ signal }),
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
          {lines.length > 1 ? <OrderPicker ordering={ordering} /> : null}
          {lines.map((line) => (
            <LineCard
              key={line.bank_line_id}
              line={line}
              bookId={bookId}
              ruled={rules.data?.[ruleOf(line)?.rule_id ?? ""]}
              reading={rules.isFetching && !rules.data}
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
          separate={
            !!categorizing.recorded_entry || paymentOf(categorizing) !== null
          }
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
