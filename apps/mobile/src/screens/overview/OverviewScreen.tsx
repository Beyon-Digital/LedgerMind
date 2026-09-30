import React from "react";
import { StyleSheet, View } from "react-native";
import { useRouter } from "expo-router";
import { useQuery } from "@tanstack/react-query";
import {
  CardShell,
  CashFlowCard,
  DataCard,
  ListRow,
  MetricCard,
  NText,
  useTheme,
} from "@finops/ui-native";

import { accountingApi, type Overview } from "../../lib/api";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { ScreenShell } from "../../components/shell";

export function OverviewScreen(): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const tenant = useActiveTenant();
  const overview = useQuery<Overview>({
    queryKey: workspaceKeys.overview(tenant),
    queryFn: ({ signal }) => accountingApi.overview({ signal }),
    staleTime: stale.overview,
  });

  const data = overview.data;
  const loading = overview.isPending;
  const chartSeries: Array<[string, string]> = (data?.chart ?? []).map(
    (cell) => [cell, "0.0000"],
  );

  return (
    <ScreenShell title="Overview">
      <NText variant="title" color={colors.textPrimary}>
        Overview
      </NText>
      <NText variant="small" color={colors.textTertiary} style={{ marginTop: -10 }}>
        A calm view of what needs your attention today.
      </NText>
      {overview.error ? (
        <CardShell>
          <NText variant="body" color={colors.dangerDefault}>
            {queryError(overview.error)}
          </NText>
        </CardShell>
      ) : null}
      <View style={styles.metricGrid}>
        <MetricCard
          label="Net cash"
          value={data?.total_assets ?? "—"}
          tone="accent"
          footer="Balance sheet"
          loading={loading}
          style={styles.metric}
        />
        <MetricCard
          label="Receivables"
          value={data?.receivables ?? "—"}
          footer={data ? `${data.receivable_count} open` : "—"}
          loading={loading}
          style={styles.metric}
        />
        <MetricCard
          label="Payables"
          value={data?.payables ?? "—"}
          footer={data ? `${data.payable_count} due soon` : "—"}
          loading={loading}
          style={styles.metric}
        />
        <MetricCard
          label="Net income"
          value={data?.net_income ?? "—"}
          footer="This month"
          loading={loading}
          style={styles.metric}
        />
      </View>
      <CashFlowCard title="Cash flow" subtitle="Money in vs money out" series={chartSeries} />
      <DataCard
        title="Recent activity"
        subtitle="Latest ledger movements"
        loading={loading}
        empty={{
          title: "Nothing yet",
          body: "Journal entries, documents, and approvals appear here.",
        }}
      >
        {(data?.activity ?? []).slice(0, 8).map((row) => (
          <ListRow
            key={row.id}
            title={row.description}
            subtitle={`${row.account_name} · ${shortDate(row.posted_at)}`}
            amount={
              row.debit_amount !== "0.0000"
                ? `−${row.debit_amount}`
                : row.credit_amount !== "0.0000"
                  ? `+${row.credit_amount}`
                  : undefined
            }
            onPress={() => router.push("/accounting/accounts" as never)}
          />
        ))}
      </DataCard>
    </ScreenShell>
  );
}

const styles = StyleSheet.create({
  metricGrid: { flexDirection: "row", flexWrap: "wrap", gap: 10 },
  metric: { flexBasis: "47%", flexGrow: 1 },
});
