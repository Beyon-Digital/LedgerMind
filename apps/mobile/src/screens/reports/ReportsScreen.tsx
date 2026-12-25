import React, { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import {
  CardShell,
  FilterChips,
  FinancialReport,
  MetricCard,
  NText,
  useTheme,
  type ReportRow,
} from "@finops/ui-native";
import { StyleSheet, View } from "react-native";
import type { IconName } from "@finops/icons";

import { accountingApi } from "../../lib/api";
import { stale, workspaceKeys } from "../../lib/query";
import { monthLabel, queryError, useActiveTenant } from "../../lib/ui-hooks";
import { ScreenShell } from "../../components/shell";
import { formatMoney } from "@finops/api-client";
import { useBaseCurrency } from "../../lib/base-currency";
import { AgingReport } from "./AgingReport";
import { PartyStatement } from "./PartyStatement";
import { TieOutReport } from "./TieOutReport";

type ReportKind =
  | "income"
  | "balance"
  | "trial"
  | "receivables"
  | "payables"
  | "statement"
  | "tie-out";

const KINDS: { value: ReportKind; label: string; icon: IconName }[] = [
  { value: "income", label: "P&L", icon: "trend" },
  { value: "balance", label: "Balance sheet", icon: "accounting" },
  { value: "trial", label: "Trial balance", icon: "book" },
  { value: "receivables", label: "Owed to you", icon: "money-in" },
  { value: "payables", label: "To pay", icon: "money-out" },
  { value: "statement", label: "Statements", icon: "document" },
  { value: "tie-out", label: "Control accounts", icon: "link" },
];

export function ReportsScreen(): React.JSX.Element {
  const { colors } = useTheme();
  const tenant = useActiveTenant();
  const base = useBaseCurrency();
  const [kind, setKind] = useState<ReportKind>("income");
  const ledger = kind === "income" || kind === "balance" || kind === "trial";
  const income = useQuery({
    queryKey: workspaceKeys.incomeStatement(tenant),
    staleTime: stale.reports,
    queryFn: ({ signal }) => accountingApi.incomeStatement({ signal }),
  });
  const balance = useQuery({
    queryKey: workspaceKeys.balanceSheet(tenant),
    staleTime: stale.reports,
    queryFn: ({ signal }) => accountingApi.balanceSheet({ signal }),
  });
  const trial = useQuery({
    queryKey: workspaceKeys.trialBalance(tenant),
    staleTime: stale.reports,
    queryFn: ({ signal }) => accountingApi.trialBalance({ signal }),
  });
  const loading = income.isLoading || balance.isLoading || trial.isLoading;
  const error =
    (income.error && queryError(income.error)) ||
    (balance.error && queryError(balance.error)) ||
    (trial.error && queryError(trial.error)) ||
    "";

  interface ReportSectionSpec {
    name: string;
    rows: ReportRow[];
    total?: string[];
  }
  interface ReportSpec {
    title: string;
    subtitle: string;
    columns: string[];
    sections: ReportSectionSpec[];
    totals?: string[];
    balanced?: boolean;
  }

  let report: ReportSpec | null = null;
  if (kind === "income" && income.data) {
    report = {
      title: "Profit & loss",
      subtitle: monthLabel(),
      columns: ["Amount"],
      sections: [income.data.revenue, income.data.expenses].map((s) => ({
        name: s.name,
        rows: s.rows.map((r) => ({
          accountNumber: r.account_number,
          accountName: r.account_name,
          amounts: [r.net_balance],
        })),
        total: [s.total],
      })),
      totals: [income.data.net_income],
    };
  } else if (kind === "balance" && balance.data) {
    report = {
      title: "Balance sheet",
      subtitle: monthLabel(),
      columns: ["Amount"],
      sections: [
        balance.data.assets,
        balance.data.liabilities,
        balance.data.equity,
      ].map((s) => ({
        name: s.name,
        rows: s.rows.map((r) => ({
          accountNumber: r.account_number,
          accountName: r.account_name,
          amounts: [r.net_balance],
        })),
        total: [s.total],
      })),
      totals: [balance.data.liabilities_plus_equity],
      balanced: balance.data.balanced,
    };
  } else if (kind === "trial" && trial.data) {
    report = {
      title: "Trial balance",
      subtitle: monthLabel(),
      columns: ["Net balance"],
      sections: [
        {
          name: "Accounts",
          rows: trial.data.rows.map((r) => ({
            accountNumber: r.account_number,
            accountName: r.account_name,
            amounts: [r.net_balance],
          })),
          total: [trial.data.total_debits],
        },
      ],
      totals: [trial.data.total_credits],
      balanced: trial.data.balanced,
    };
  }

  return (
    <ScreenShell route="/reports" measure="list" title="Reports">
      <FilterChips options={KINDS} value={kind} onChange={setKind} />
      {kind === "receivables" || kind === "payables" ? (
        <AgingReport key={kind} side={kind === "receivables" ? "AR" : "AP"} />
      ) : null}
      {kind === "statement" ? <PartyStatement /> : null}
      {kind === "tie-out" ? <TieOutReport /> : null}
      {ledger ? (
        <>
          <View style={styles.metricGrid}>
            <MetricCard
              icon="trend"
              label="Net income"
              value={
                income.data ? formatMoney(income.data.net_income, base) : "—"
              }
              footer="This period"
              tone="accent"
              loading={loading}
              style={styles.metric}
            />
            <MetricCard
              icon="assets"
              label="Total assets"
              value={
                balance.data
                  ? formatMoney(balance.data.assets.total, base)
                  : "—"
              }
              footer="Balance sheet"
              loading={loading}
              style={styles.metric}
            />
          </View>
          {error ? (
            <CardShell>
              <NText variant="body" color={colors.dangerDefault}>
                {error}
              </NText>
            </CardShell>
          ) : null}
          {report ? (
            <FinancialReport
              icon="reports"
              title={report.title}
              subtitle={report.subtitle}
              columns={report.columns}
              sections={report.sections}
              totals={report.totals}
              currency={base}
            />
          ) : (
            <CardShell
              icon="reports"
              title={
                kind === "income"
                  ? "Profit & loss"
                  : kind === "balance"
                    ? "Balance sheet"
                    : "Trial balance"
              }
            >
              <NText variant="small" color={colors.textTertiary}>
                {loading ? "Loading…" : "No data for this statement yet."}
              </NText>
            </CardShell>
          )}
        </>
      ) : null}
    </ScreenShell>
  );
}

const styles = StyleSheet.create({
  metricGrid: { flexDirection: "row", flexWrap: "wrap", gap: 10 },
  metric: { flexBasis: "47%", flexGrow: 1 },
});
