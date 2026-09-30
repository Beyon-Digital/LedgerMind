import { useInfiniteQuery, useQuery } from "@tanstack/react-query";

import {
  Badge,
  Button,
  DataCard,
  ErrorState,
  PageHeader,
  RecordRow,
} from "@finops/ui";
import { accountingApi } from "../../lib/accounting-api";
import { stale, workspaceKeys } from "../../lib/query";
import { navigate } from "../../lib/router";
import { useActiveTenant, queryError, shortDate } from "../../lib/ui-hooks";

/** AccountDetailPage — one account's detail + its general-ledger history
 * (keyset-paged, newest window first). */
export function AccountDetailPage({ number }: { number: string }): React.JSX.Element {
  const tenant = useActiveTenant();
  const detail = useQuery({
    queryKey: workspaceKeys.account(number, tenant),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => accountingApi.account(number, { signal }),
  });
  const ledger = useInfiniteQuery({
    queryKey: workspaceKeys.accountLedger(number, tenant),
    staleTime: stale.accounts,
    queryFn: ({ pageParam, signal }) =>
      accountingApi.accountLedgerPage(number, { cursor: pageParam, limit: 100, signal }),
    initialPageParam: "",
    getNextPageParam: (last) => last.next_cursor ?? undefined,
  });
  const account = detail.data?.account ?? null;
  // Pages arrive newest-window → older; render oldest-first by reversing
  // the page order (each page's rows stay chronological).
  const lines = ledger.data ? ledger.data.pages.slice().reverse().flatMap((p) => p.rows) : [];
  const error =
    (detail.error && queryError(detail.error)) || (ledger.error && queryError(ledger.error)) || "";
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
        <Button variant="secondary" onClick={() => navigate("/app/accounting/accounts")}>
          Back to accounts
        </Button>
      </div>
    );
  return (
    <div className="lm-page">
      <PageHeader
        title={account ? `${account.account_number} · ${account.account_name}` : "Account"}
        subtitle={
          account ? `Current balance ${account.balance}` : "Loading account details…"
        }
        actions={
          <>
            <Button variant="ghost" onClick={() => navigate("/app/accounting/accounts")}>
              ← Accounts
            </Button>
            {account ? (
              <Badge tone={account.is_active ? "success" : "neutral"}>
                {account.is_active ? "Active" : "Inactive"}
              </Badge>
            ) : null}
          </>
        }
      />
      <DataCard
        title="General ledger"
        subtitle="Posting history"
        loading={!account || ledger.isLoading}
        error={null}
        empty={{ title: "No postings yet", body: "No postings have reached this account." }}
        footer={
          ledger.hasNextPage ? (
            <Button
              variant="ghost"
              size="sm"
              onClick={() => void ledger.fetchNextPage()}
              loading={ledger.isFetchingNextPage}
            >
              Load older entries
            </Button>
          ) : undefined
        }
      >
        {lines.map((line) => (
          <RecordRow
            key={line.id}
            title={line.description || "Journal entry"}
            subtitle={shortDate(line.posted_at)}
            trailingTop={line.debit_amount !== "0.0000" ? line.debit_amount : line.credit_amount}
            trailingBottom={`Balance ${line.running_balance}`}
          />
        ))}
      </DataCard>
    </div>
  );
}
