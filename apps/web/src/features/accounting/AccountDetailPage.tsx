import { useInfiniteQuery, useQuery } from "@tanstack/react-query";

import { Badge, Button, DataCard, ErrorState, PageHeader, RecordRow } from "@finops/ui";
import { findAccountByNumber, listAccountLines, usePrimaryBook } from "../../lib/finance";
import { stale, workspaceKeys } from "../../lib/query";
import { useActiveTenant, queryError, shortDate } from "../../lib/ui-hooks";
import { useBaseCurrency } from "../../lib/base-currency";
import { formatAmount } from "@finops/api-client";

/** AccountDetailPage — one account's detail + its general-ledger history.
 * v2: the account resolves through the book's ordered account list and the
 * history is `temporal/journal_lines` (keyset-paged, chronological — newest
 * pages fetch forward). The v1 `running_balance` column has no v2 read yet
 * (reported gap) — the row shows currency + reversal lineage instead. */
export function AccountDetailPage({ number }: { number: string }): React.JSX.Element {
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
    queryFn: ({ signal }) => findAccountByNumber(bookId as string, number, { signal }),
  });
  const account = detail.data ?? null;
  const ledger = useInfiniteQuery({
    queryKey: workspaceKeys.accountLedger(number, tenant, bookId ?? "none"),
    staleTime: stale.accounts,
    enabled: bookId != null && account != null,
    queryFn: ({ pageParam, signal }) =>
      listAccountLines(bookId as string, (account as { id: string }).id, pageParam, 100, {
        signal,
      }),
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
  if (error)
    return (
      <div className="lm-page">
        <ErrorState
          title="Account details are unavailable"
          body={error}
          onRetry={() => {
            void detail.refetch();
            void ledger.refetch();
          }}
        />
      </div>
    );
  return (
    <div className="lm-page">
      <PageHeader
        title={account ? `${account.account_number} · ${account.account_name}` : "Account"}
        subtitle={account ? `Current balance ${formatAmount(account.balance, base)}` : undefined}
        actions={
          account ? (
            <Badge tone={account.is_active ? "success" : "neutral"}>
              {account.is_active ? "Active" : "Inactive"}
            </Badge>
          ) : undefined
        }
      />
      <DataCard
        title="General ledger"
        icon="book"
        loading={book.isLoading || detail.isLoading || ledger.isLoading}
        error={null}
        empty={{ title: "No postings yet" }}
        footer={
          ledger.hasNextPage ? (
            <Button
              variant="ghost"
              size="sm"
              onClick={() => void ledger.fetchNextPage()}
              loading={ledger.isFetchingNextPage}
            >
              Load more entries
            </Button>
          ) : undefined
        }
      >
        {lines.map((line) => (
          <RecordRow
            key={line.line_id}
            icon={line.reversal_of ? "refresh" : "book"}
            title={line.journal_description || "Journal entry"}
            subtitle={shortDate(line.posted_at)}
            trailingTop={formatAmount(
              line.debit !== "0.0000" ? line.debit : line.credit,
              line.currency,
            )}
            trailingBottom={line.reversal_of ? `${line.currency} · reversal` : line.currency}
          />
        ))}
      </DataCard>
    </div>
  );
}
