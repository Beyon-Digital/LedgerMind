import React from "react";
import { useLocalSearchParams, useRouter } from "expo-router";
import { useInfiniteQuery, useQuery } from "@tanstack/react-query";
import {
  Badge,
  Button,
  DataCard,
  ErrorState,
  ListRow,
} from "@finops/ui-native";

import {
  findAccountByNumber,
  listAccountLines,
  usePrimaryBook,
} from "../../lib/finance";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { ScreenShell } from "../../components/shell";
import { useBaseCurrency } from "../../lib/base-currency";
import { formatMoney } from "@finops/api-client";

/** Account detail + ledger history.
 * v2: the account resolves through the book's ordered account list and the
 * history is `temporal/journal_lines` (keyset-paged, chronological — newer
 * pages fetch forward). The v1 `running_balance` column has no v2 read yet
 * (reported gap) — the row shows currency + reversal lineage instead. */
export function AccountDetailScreen(): React.JSX.Element {
  const { number: raw } = useLocalSearchParams<{ number: string }>();
  const number = decodeURIComponent(raw ?? "");
  const router = useRouter();
  const tenant = useActiveTenant();
  const base = useBaseCurrency();
  const book = usePrimaryBook();
  const bookId = book.data ?? null;
  const detail = useQuery({
    queryKey: workspaceKeys.account(number, tenant, bookId ?? "none"),
    staleTime: stale.accounts,
    enabled: bookId != null,
    // The ordered list doubles as the by-number index — the found row carries
    // the same committed-balance projection as `reads/core/account`.
    queryFn: ({ signal }) =>
      findAccountByNumber(bookId as string, number, { signal }),
  });
  const account = detail.data ?? null;
  const ledger = useInfiniteQuery({
    queryKey: workspaceKeys.accountLedger(number, tenant, bookId ?? "none"),
    staleTime: stale.accounts,
    enabled: bookId != null && account != null,
    queryFn: ({ pageParam, signal }) =>
      listAccountLines(
        bookId as string,
        (account as { id: string }).id,
        pageParam,
        100,
        {
          signal,
        },
      ),
    initialPageParam: null as string | null,
    getNextPageParam: (last) =>
      last.page.has_more ? (last.page.next_cursor ?? undefined) : undefined,
  });
  // journal_lines is chronological (accounting_date, head_seq, ordinal) — no
  // reorder; newer pages append at the end.
  const lines = ledger.data ? ledger.data.pages.flatMap((p) => p.rows) : [];
  const error =
    (book.error && queryError(book.error)) ||
    (detail.error && queryError(detail.error)) ||
    (ledger.error && queryError(ledger.error)) ||
    "";

  if (error) {
    return (
      <ScreenShell route="/accounting/accounts" title="Account">
        <ErrorState
          title="Account details are unavailable"
          body={error}
          onRetry={() => {
            void detail.refetch();
            void ledger.refetch();
          }}
        />
        <Button variant="secondary" onPress={() => router.back()}>
          Back to accounts
        </Button>
      </ScreenShell>
    );
  }

  return (
    <ScreenShell
      route="/accounting/accounts"
      title={account ? account.account_name : "Account"}
    >
      {account ? (
        <Badge tone={account.is_active ? "success" : "neutral"}>
          {account.is_active ? "Active" : "Inactive"} · Balance{" "}
          {formatMoney(account.balance, base)}
        </Badge>
      ) : null}
      <DataCard
        icon="book"
        title="General ledger"
        subtitle="Posting history"
        loading={book.isLoading || detail.isLoading || ledger.isLoading}
        empty={{
          title: "No postings yet",
          body: "No postings have reached this account.",
        }}
        footer={
          ledger.hasNextPage ? (
            <Button
              variant="ghost"
              size="sm"
              onPress={() => void ledger.fetchNextPage()}
              loading={ledger.isFetchingNextPage}
            >
              Load more entries
            </Button>
          ) : undefined
        }
      >
        {lines.map((line) => (
          <ListRow
            key={line.line_id}
            title={line.journal_description || "Journal entry"}
            subtitle={shortDate(line.posted_at)}
            amount={formatMoney(
              line.debit !== "0.0000" ? line.debit : line.credit,
              line.currency,
            )}
            trailingBottom={
              line.reversal_of ? `${line.currency} · reversal` : line.currency
            }
          />
        ))}
      </DataCard>
    </ScreenShell>
  );
}
