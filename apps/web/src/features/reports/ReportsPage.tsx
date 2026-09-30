import { useState } from "react";
import { useQuery } from "@tanstack/react-query";

import {
  CardShell,
  Divider,
  ErrorState,
  FinancialReport,
  KPIGrid,
  MetricCard,
  PageHeader,
  Segmented,
} from "@finops/ui";
import { accountingApi } from "../../lib/accounting-api";
import { stale, workspaceKeys } from "../../lib/query";
import { monthLabel, queryError, useActiveTenant } from "../../lib/ui-hooks";

type ReportKind = "income" | "balance" | "trial";

/** ReportsPage — statement cards + the full FinancialReport table for the
 * selected statement (income statement, balance sheet, trial balance). */
export function ReportsPage(): React.JSX.Element {
  const tenant = useActiveTenant();
  const [kind, setKind] = useState<ReportKind>("income");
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
  const taxes = useQuery({
    queryKey: workspaceKeys.taxCodes(tenant),
    staleTime: stale.tax,
    queryFn: ({ signal }) => accountingApi.taxCodes({ signal }),
  });
  const loading = income.isLoading || balance.isLoading || trial.isLoading || taxes.isLoading;
  const error =
    (income.error && queryError(income.error)) ||
    (balance.error && queryError(balance.error)) ||
    (trial.error && queryError(trial.error)) ||
    (taxes.error && queryError(taxes.error)) ||
    "";

  const report =
    kind === "income" && income.data
      ? {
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
        }
      : kind === "balance" && balance.data
        ? {
            title: "Balance sheet",
            subtitle: monthLabel(),
            columns: ["Amount"],
            sections: [balance.data.assets, balance.data.liabilities, balance.data.equity].map(
              (s) => ({
                name: s.name,
                rows: s.rows.map((r) => ({
                  accountNumber: r.account_number,
                  accountName: r.account_name,
                  amounts: [r.net_balance],
                })),
                total: [s.total],
              }),
            ),
            totals: [balance.data.liabilities_plus_equity],
            balanced: balance.data.balanced,
          }
        : kind === "trial" && trial.data
          ? {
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
            }
          : null;

  return (
    <div className="lm-page">
      <PageHeader
        title="Reports"
        subtitle="Use a clean view of the books to make the next decision."
        actions={
          <Segmented<ReportKind>
            value={kind}
            onChange={setKind}
            options={[
              { value: "income", label: "P&L" },
              { value: "balance", label: "Balance" },
              { value: "trial", label: "Trial" },
            ]}
          />
        }
      />
      <KPIGrid>
        <MetricCard
          label="Profit & loss"
          value={income.data?.net_income ?? "—"}
          footer="Net income"
          loading={loading}
        />
        <MetricCard
          label="Balance sheet"
          value={balance.data?.assets.total ?? "—"}
          footer={balance.data ? (balance.data.balanced ? "Balanced" : "Unbalanced") : "—"}
          loading={loading}
        />
        <MetricCard
          label="Trial balance"
          value={trial.data?.total_debits ?? "—"}
          footer={trial.data ? (trial.data.balanced ? "Balanced" : "Difference") : "—"}
          loading={loading}
        />
        <MetricCard
          label="Tax codes"
          value={taxes.data ? String(taxes.data.tax_codes.length) : "—"}
          footer="Configured"
          loading={loading}
        />
      </KPIGrid>
      {error ? (
        <ErrorState
          title="Reports unavailable"
          body={error}
          onRetry={() => {
            void income.refetch();
            void balance.refetch();
            void trial.refetch();
          }}
        />
      ) : report ? (
        <FinancialReport
          title={report.title}
          subtitle={report.subtitle}
          columns={report.columns}
          sections={report.sections}
          totals={report.totals}
          balanced={"balanced" in report ? report.balanced : undefined}
          loading={loading}
        />
      ) : (
        <CardShell title="Report" subtitle={monthLabel()}>
          <Divider />
        </CardShell>
      )}
    </div>
  );
}
