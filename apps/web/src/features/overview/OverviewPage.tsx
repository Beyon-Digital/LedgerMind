import { useState } from "react";
import { useQuery } from "@tanstack/react-query";

import {
  Button,
  CardShell,
  CashFlowCard,
  DataCard,
  EmptyState,
  KPIGrid,
  MetricCard,
  PageHeader,
  RecentActivityCard,
  TransactionRow,
} from "@finops/ui";
import { accountingApi, scaledMoney } from "../../lib/accounting-api";
import { stale, workspaceKeys } from "../../lib/query";
import { navigate } from "../../lib/router";
import { useActiveTenant, queryError, shortDate, monthLabel } from "../../lib/ui-hooks";

/** Overview — Figma desktop/mobile screen: greeting header, KPI metric
 * cards, cash-flow chart + recent activity, transactions list card. */
export function OverviewPage(): React.JSX.Element {
  const tenant = useActiveTenant();
  const overview = useQuery({
    queryKey: workspaceKeys.overview(tenant),
    staleTime: stale.overview,
    queryFn: ({ signal }) => accountingApi.overview({ signal }),
  });
  const [search, setSearch] = useState("");
  const loading = overview.isLoading;
  const error = overview.error ? queryError(overview.error) : "";
  const data = overview.data;
  const activity = (data?.activity ?? [])
    .map((line) => ({
      id: line.id,
      title: line.description || "Journal entry",
      date: shortDate(line.posted_at),
      detail: `${shortDate(line.posted_at)} · ${line.account_name}`,
      account: line.account_name,
      amount: line.debit_amount !== "0.0000" ? line.debit_amount : line.credit_amount,
    }))
    .filter(
      (row) =>
        !search.trim() ||
        `${row.title} ${row.account}`.toLowerCase().includes(search.trim().toLowerCase()),
    );
  const recent = (data?.activity ?? []).slice(0, 4).map((line) => ({
    id: line.id,
    title: line.description || "Journal entry",
    meta: `${shortDate(line.posted_at)} · ${line.account_name}`,
    icon: "sparkles" as const,
  }));
  const journalOpen = () => navigate("/app/accounting/accounts");
  return (
    <div className="lm-page">
      <PageHeader
        title="Overview"
        subtitle={`Financial pulse for ${monthLabel()}`}
        actions={
          <>
            <Button variant="secondary" onClick={journalOpen}>
              Open ledger
            </Button>
            <Button onClick={() => navigate("/app/accounting/accounts")}>New entry</Button>
          </>
        }
      />
      <KPIGrid>
        <MetricCard
          label="Net cash"
          value={data?.total_assets ?? "—"}
          tone="accent"
          footer="Balance sheet"
          loading={loading}
        />
        <MetricCard
          label="Receivables"
          value={data?.receivables ?? "—"}
          footer={data ? `${data.receivable_count} open` : "—"}
          loading={loading}
        />
        <MetricCard
          label="Payables"
          value={data?.payables ?? "—"}
          footer={data ? `${data.payable_count} due soon` : "—"}
          loading={loading}
        />
        <MetricCard
          label="Net income"
          value={data?.net_income ?? "—"}
          footer="This month"
          loading={loading}
        />
      </KPIGrid>
      <div className="lm-grid-2">
        <CashFlowCard
          title="Cash flow"
          subtitle="Money in vs money out"
          series={(data?.chart ?? []).map((cell) => [cell, "0.0000"] as [string, string])}
        />
        <RecentActivityCard
          title="Recent activity"
          items={recent}
          onViewAll={journalOpen}
        />
      </div>
      {data && data.chart.every((cell) => scaledMoney(cell) === 0n) ? (
        <CardShell title="Cash flow" subtitle="Money in vs money out">
          <EmptyState title="No postings in the last 30 days." />
        </CardShell>
      ) : null}
      <DataCard
        title="Transactions"
        filter={{
          search,
          onSearchChange: setSearch,
          searchPlaceholder: "Search transactions…",
        }}
        loading={loading}
        error={error ? { message: error } : null}
        onRetry={() => void overview.refetch()}
        empty={
          !error
            ? {
                title: search ? "No matching rows" : "No journal postings yet",
                body: search
                  ? "Try a different name, account, or amount."
                  : "Post your first entry to see it here.",
              }
            : null
        }
      >
        {activity.map((row) => (
          <TransactionRow
            key={row.id}
            date={row.date}
            title={row.title}
            subtitle={row.account}
            status={{ label: "Posted", tone: "success" }}
            amount={row.amount}
            onMore={() => navigate("/app/accounting/accounts")}
          />
        ))}
      </DataCard>
    </div>
  );
}
