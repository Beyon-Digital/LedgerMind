//! Sorting bank payments. First what they are already linked to, one tap each:
//! an invoice, a bill, an entry in the books, a rule. Then everybody else,
//! grouped by whom the money went to or came from, so one answer sorts all of
//! a person's or a shop's payments, and is remembered for the next statement.

import React, { useMemo, useRef, useState } from "react";
import { StyleSheet, View } from "react-native";
import { useLocalSearchParams, useRouter } from "expo-router";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  formatAmount,
  type OpenDocument,
  type PaymentLink,
} from "@finops/api-client";
import {
  Button,
  Card,
  EmptyState,
  ErrorState,
  FilterChips,
  ListRow,
  MoneyText,
  NIcon,
  NText,
  Progress,
  useTheme,
} from "@finops/ui-native";

import { ScreenShell } from "../../components/shell";
import { RowsSkeleton } from "../../components/skeletons";
import { usePrimaryBook } from "../../lib/finance";
import { useCan } from "../../lib/items";
import { useChart } from "../../lib/pickers";
import { invalidateLedgerWrites, stale, workspaceKeys } from "../../lib/query";
import {
  documentName,
  everyLine,
  likelyAnswer,
  linkLine,
  openDocuments,
  quickAnswers,
  sortLines,
  type PayeeGroup,
} from "../../lib/sorting";
import {
  paymentOf,
  ruleOf,
  ruleOutcomes,
  type ReviewLine,
} from "../../lib/standard";
import { useBankSummaries } from "../../lib/standard-hooks";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { CategorizeSheet, lineTitle } from "./CategorizeSheet";
import { GroupSheet } from "./GroupSheet";
import { LineCard } from "./LineCard";
import { RefusalNotice } from "./RefusalNotice";

/** Sections longer than this open in parts. */
const SHOWN = 12;

export const paymentsWord = (n: number) =>
  n === 1 ? "1 payment" : `${n} payments`;

export const span = (group: PayeeGroup) =>
  group.from === group.to
    ? shortDate(group.from)
    : `${shortDate(group.from)} to ${shortDate(group.to)}`;

const WHY: Record<PaymentLink["because"], string> = {
  number: "Its number is in the payment",
  name: "Same name and amount",
  amount: "Same amount",
};

/** The payment on one side, the invoice or bill on the other. */
function LinkCard({
  line,
  link,
  bank,
  onNo,
}: {
  line: ReviewLine;
  link: PaymentLink;
  bank: { fundingAccountId: string | null; bookId: string } | null;
  onNo: () => void;
}): React.JSX.Element {
  const { colors } = useTheme();
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const keys = useRef(new Map<string, string>());
  const { document } = link;
  const link_ = useMutation({
    meta: { success: "Linked" },
    mutationFn: () => {
      if (!bank) throw new Error("Your books are still loading. Try again.");
      return linkLine(line, document, bank, keys.current);
    },
    onSettled: () =>
      Promise.all([
        client.invalidateQueries({ queryKey: workspaceKeys.banking(tenant) }),
        invalidateLedgerWrites(client, tenant),
      ]),
  });
  const side = (title: string, detail: string, amount: string) => (
    <View style={styles.side}>
      <View style={styles.sideWords}>
        <NText variant="strong" color={colors.textPrimary} numberOfLines={1}>
          {title}
        </NText>
        <NText variant="small" color={colors.textTertiary} numberOfLines={1}>
          {detail}
        </NText>
      </View>
      <MoneyText variant="strong" amount={amount} color={colors.textPrimary} />
    </View>
  );
  return (
    <Card>
      <View style={{ gap: 10 }}>
        {side(
          lineTitle(line),
          `${line.direction === "IN" ? "Money in" : "Money out"} · ${shortDate(line.booking_date)}`,
          formatAmount(line.amount, line.currency),
        )}
        <View style={styles.tie}>
          <NIcon name="link" size={16} color={colors.accentDefault} />
          <NText variant="small" color={colors.textSecondary}>
            {WHY[link.because]}
          </NText>
        </View>
        {side(
          documentName(document),
          document.party_name || "No name",
          formatAmount(document.open_amount, document.currency),
        )}
        {link_.error ? <RefusalNotice error={link_.error} /> : null}
        <View style={styles.answers}>
          <View style={{ flex: 1 }}>
            <Button
              block
              loading={link_.isPending}
              disabled={link_.isPending}
              accessibilityLabel={`Link ${lineTitle(line)} to ${documentName(document)}`}
              onPress={() => link_.mutate()}
            >
              Yes, link them
            </Button>
          </View>
          <Button
            variant="ghost"
            disabled={link_.isPending}
            accessibilityLabel={`${lineTitle(line)} is not ${documentName(document)}`}
            onPress={onNo}
          >
            No
          </Button>
        </View>
      </View>
    </Card>
  );
}

export function ReviewScreen(): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const params = useLocalSearchParams<{ bank_account_id?: string }>();
  const tenant = useActiveTenant();
  const book = usePrimaryBook();
  const bookId = book.data ?? null;
  const can = useCan();
  const accounts = useBankSummaries();
  const chart = useChart();
  const [accountId, setAccountId] = useState(params.bank_account_id ?? "");
  const [opened, setOpened] = useState<PayeeGroup | null>(null);
  const [single, setSingle] = useState<ReviewLine | null>(null);
  const [refused, setRefused] = useState<ReadonlySet<string>>(new Set());
  const [shown, setShown] = useState(SHOWN);
  /** How many there were when the page opened, for how far along this is. */
  const begun = useRef(0);

  const queue = useQuery({
    queryKey: [
      ...workspaceKeys.banking(tenant),
      "review-queue",
      "all",
      bookId,
      accountId,
    ],
    staleTime: stale.overview,
    enabled: book.data !== undefined,
    queryFn: ({ signal }) => everyLine(accountId || null, bookId, { signal }),
    // Sorting refreshes it: the list stays while the next one arrives.
    placeholderData: (previous) => previous,
  });
  const documents = useQuery({
    queryKey: [...workspaceKeys.banking(tenant), "open-documents", bookId],
    staleTime: stale.overview,
    enabled: book.data !== undefined,
    // Without them there are no links to offer, and the rest still works.
    retry: false,
    queryFn: ({ signal }) => openDocuments(bookId, { signal }),
  });
  const lines = useMemo(() => queue.data?.lines ?? [], [queue.data]);
  const sorted = useMemo(
    () => sortLines(lines, documents.data ?? [], refused),
    [lines, documents.data, refused],
  );
  begun.current = Math.max(begun.current, lines.length);
  const summaries = accounts.data ?? [];
  const rules = useQuery({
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
  const fundingOf = (line: ReviewLine) =>
    summaries.find((a) => a.bank_account_id === line.bank_account_id)
      ?.funding_account_id ?? null;
  const answers = {
    IN: quickAnswers("IN", chart.data ?? []),
    OUT: quickAnswers("OUT", chart.data ?? []),
  };
  const matched = sorted.explained.length + sorted.linked.length;
  const done = begun.current - lines.length;

  const heading = (title: string) => (
    <NText
      variant="heading"
      accessibilityRole="header"
      color={colors.textPrimary}
      style={styles.heading}
    >
      {title}
    </NText>
  );
  return (
    <ScreenShell route="/banking/review" title="Sort payments">
      {summaries.length > 1 ? (
        <FilterChips
          value={accountId}
          onChange={(next) => {
            begun.current = 0;
            setAccountId(next);
          }}
          options={[
            { value: "", label: "All accounts", icon: "bank" },
            ...summaries.map((a) => ({
              value: a.bank_account_id,
              label: a.display_name,
              icon: "bank" as const,
              details: [paymentsWord(a.to_review_count)],
            })),
          ]}
        />
      ) : null}
      {queue.isError && !queue.data ? (
        <ErrorState
          title="Couldn’t load your payments"
          body={queryError(queue.error)}
          onRetry={() => void queue.refetch()}
        />
      ) : queue.isPending || book.isLoading ? (
        <RowsSkeleton label="Loading your payments" rows={6} />
      ) : lines.length === 0 ? (
        <EmptyState
          icon="check"
          title={done > 0 ? "All sorted" : "Nothing to sort"}
          action={
            <Button
              variant="secondary"
              icon="upload"
              onPress={() => router.push("/banking/import" as never)}
            >
              Add a bank statement
            </Button>
          }
        />
      ) : (
        <>
          <View style={{ gap: 8 }}>
            <NText variant="body" color={colors.textSecondary}>
              {`${paymentsWord(lines.length)}${queue.data?.more ? " and more" : ""} left to sort`}
            </NText>
            {done > 0 ? (
              <Progress
                value={done}
                max={begun.current}
                accessibilityLabel="Payments sorted"
                valueText={`${done} of ${begun.current} sorted`}
              />
            ) : null}
          </View>
          {matched > 0 ? (
            <>
              {heading(
                matched === 1 ? "Found a match" : `${matched} matches found`,
              )}
              {sorted.linked.map(({ line, link }) => {
                const funding = fundingOf(line);
                return (
                  <LinkCard
                    key={line.bank_line_id}
                    line={line}
                    link={link}
                    bank={bookId ? { fundingAccountId: funding, bookId } : null}
                    onNo={() =>
                      setRefused((old) => new Set(old).add(line.bank_line_id))
                    }
                  />
                );
              })}
              {sorted.explained.map((line) => (
                <LineCard
                  key={line.bank_line_id}
                  line={line}
                  bookId={bookId}
                  ruled={rules.data?.[ruleOf(line)?.rule_id ?? ""]}
                  reading={rules.isFetching && !rules.data}
                  onCategorize={() => setSingle(line)}
                />
              ))}
            </>
          ) : null}
          {sorted.groups.length > 0 ? (
            <>
              {heading("What were these for?")}
              <Card style={{ paddingVertical: 4 }}>
                {sorted.groups.slice(0, shown).map((group) => (
                  <GroupRow
                    key={group.key}
                    group={group}
                    likely={
                      likelyAnswer(group.name, answers[group.direction])
                        ?.label ?? null
                    }
                    onPress={() => setOpened(group)}
                  />
                ))}
              </Card>
              {sorted.groups.length > shown ? (
                <Button
                  variant="secondary"
                  onPress={() => setShown((n) => n + SHOWN * 2)}
                >
                  {`Show ${Math.min(SHOWN * 2, sorted.groups.length - shown)} more`}
                </Button>
              ) : null}
            </>
          ) : null}
        </>
      )}
      {opened && bookId ? (
        <GroupSheet
          key={opened.key}
          group={opened}
          bookId={bookId}
          fundingAccountId={fundingOf(opened.lines[0]!)}
          accounts={chart.data ?? []}
          accountsLoading={chart.isLoading}
          answers={answers[opened.direction]}
          documents={(documents.data ?? []).filter(
            (document: OpenDocument) =>
              document.currency === opened.currency &&
              (document.side === "RECEIVABLE") === (opened.direction === "IN"),
          )}
          mayRemember={can("banking.rule.upsert") && can("banking.rule.apply")}
          onSingle={(line) => {
            setOpened(null);
            setSingle(line);
          }}
          onClose={() => setOpened(null)}
        />
      ) : null}
      {single && bookId ? (
        <CategorizeSheet
          key={single.bank_line_id}
          line={single}
          separate={!!single.recorded_entry || paymentOf(single) !== null}
          bookId={bookId}
          fundingAccountId={fundingOf(single)}
          onClose={() => setSingle(null)}
        />
      ) : null}
    </ScreenShell>
  );
}

function GroupRow({
  group,
  likely,
  onPress,
}: {
  group: PayeeGroup;
  likely: string | null;
  onPress: () => void;
}): React.JSX.Element {
  const many = group.lines.length > 1;
  return (
    <ListRow
      icon={group.direction === "IN" ? "money-in" : "money-out"}
      title={group.name}
      subtitle={[
        many ? paymentsWord(group.lines.length) : shortDate(group.from),
        likely ? `${likely}?` : null,
      ]
        .filter(Boolean)
        .join(" · ")}
      amount={`${group.direction === "IN" ? "+" : "−"}${formatAmount(group.total, group.currency)}`}
      onPress={onPress}
    />
  );
}

const styles = StyleSheet.create({
  heading: { marginTop: 8 },
  side: { flexDirection: "row", alignItems: "center", gap: 12 },
  sideWords: { flex: 1, minWidth: 0 },
  tie: { flexDirection: "row", alignItems: "center", gap: 8 },
  answers: { flexDirection: "row", alignItems: "center", gap: 8 },
});
