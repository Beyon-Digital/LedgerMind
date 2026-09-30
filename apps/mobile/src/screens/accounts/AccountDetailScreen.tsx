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

import { accountingApi } from "../../lib/api";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { ScreenShell } from "../../components/shell";

export function AccountDetailScreen(): React.JSX.Element {
  const { number: raw } = useLocalSearchParams<{ number: string }>();
  const number = decodeURIComponent(raw ?? "");
  const router = useRouter();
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
  const lines = ledger.data
    ? ledger.data.pages.slice().reverse().flatMap((p) => p.rows)
    : [];
  const error =
    (detail.error && queryError(detail.error)) ||
    (ledger.error && queryError(ledger.error)) ||
    "";

  if (error) {
    return (
      <ScreenShell title="Account">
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
    <ScreenShell title={account ? account.account_name : "Account"}>
      {account ? (
        <Badge tone={account.is_active ? "success" : "neutral"}>
          {account.is_active ? "Active" : "Inactive"} · Balance {account.balance}
        </Badge>
      ) : null}
      <DataCard
        title="General ledger"
        subtitle="Posting history"
        loading={!account || ledger.isLoading}
        empty={{ title: "No postings yet", body: "No postings have reached this account." }}
        footer={
          ledger.hasNextPage ? (
            <Button
              variant="ghost"
              size="sm"
              onPress={() => void ledger.fetchNextPage()}
              loading={ledger.isFetchingNextPage}
            >
              Load older entries
            </Button>
          ) : undefined
        }
      >
        {lines.map((line) => (
          <ListRow
            key={line.id}
            title={line.description || "Journal entry"}
            subtitle={shortDate(line.posted_at)}
            amount={
              line.debit_amount !== "0.0000" ? line.debit_amount : line.credit_amount
            }
            trailingBottom={`Balance ${line.running_balance}`}
          />
        ))}
      </DataCard>
    </ScreenShell>
  );
}
