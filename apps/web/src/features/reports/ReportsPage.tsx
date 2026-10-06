//! `screen.report` (expert-workbench) — the business-report surface:
//! statement KPIs (server-computed Monetary_Strings), the full
//! FinancialReport for the selected statement, and the control tie-out
//! (GL vs subledger reconciliation — the report an accountant actually
//! checks before trusting the statements).

import { useState } from "react";
import { useQuery } from "@tanstack/react-query";

import {
  Badge,
  CardShell,
  Divider,
  ErrorState,
  FinancialReport,
  KPIGrid,
  MetricCard,
  Segmented,
} from "@finops/ui";
import { accountingApi } from "../../lib/accounting-api";
import { stale, workspaceKeys } from "../../lib/query";
import { monthLabel, queryError, useActiveTenant } from "../../lib/ui-hooks";
import {
  BookScopeSelect,
  TableCard,
  Workbench,
  displayMoney,
  statusTone,
  titleCase,
  useBookScope,
} from "../workbench/Workbench";
import { financeV2, unwrapV2Read } from "@finops/api-client";
import type { JsonValue } from "@finops/api-client";

type ReportKind = "income" | "balance" | "trial";

interface TieOutRow {
  side: string;
  currency: string;
  account_id: string;
  account_number: string;
  gl_balance: string;
  gl_line_count: number;
  subledger_residual: string;
  settlement_held: string;
  expected: string;
  difference: string;
  functional_gl_balance?: string | null;
}

interface TieOutGap {
  side: string | null;
  currency: string | null;
  role: string;
  scope: string;
  reason: string;
}

interface ControlTieOut {
  book_id: string;
  as_of: string;
  rows: TieOutRow[];
  gaps: TieOutGap[];
  read_cutoff?: JsonValue;
}

/** `reporting/control_tie_out` — spec-scoped (as_of + book). */
async function getControlTieOut(
  bookId: string | undefined,
  asOf: string,
  options: { signal?: AbortSignal } = {},
): Promise<ControlTieOut> {
  return unwrapV2Read<ControlTieOut>(
    await financeV2.reads.readReportingControlTieOut(
      { spec: { as_of: asOf, book_id: bookId ?? null, currency: null } },
      options,
    ),
  );
}

export function ReportsPage(): React.JSX.Element {
  const tenant = useActiveTenant();
  const scope = useBookScope();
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
  const asOf = new Date().toISOString().slice(0, 10);
  const tieOut = useQuery({
    queryKey: [...workspaceKeys.reports(tenant), "control-tie-out", scope.bookId ?? "none", asOf],
    staleTime: stale.reports,
    enabled: scope.bookId != null,
    queryFn: ({ signal }) => getControlTieOut(scope.bookId ?? undefined, asOf, { signal }),
  });
  const loading = income.isLoading || balance.isLoading || trial.isLoading;
  const error =
    (income.error && queryError(income.error)) ||
    (balance.error && queryError(balance.error)) ||
    (trial.error && queryError(trial.error)) ||
    "";

  const tieRows = tieOut.data?.rows ?? [];
  // Exact-string comparison — a row ties out iff its difference is exactly
  // "0.0000"; anything else (including an absent row set with gaps) shows
  // as attention, never a guessed zero.
  const outRows = tieRows.filter((r) => (r.difference ?? "").trim() !== "0.0000");
  const tieState = tieOut.data
    ? outRows.length === 0 && tieOut.data.gaps.length === 0
      ? "tied"
      : "attention"
    : null;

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
    <Workbench
      title="Business report"
      subtitle="Server-computed statements with source and freshness."
      scope={<BookScopeSelect scope={scope} />}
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
    >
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
          label="Control tie-out"
          value={
            tieState === "tied" ? "Tied" : tieState === "attention" ? `${outRows.length}` : "—"
          }
          footer={
            tieOut.isLoading
              ? "Loading"
              : tieState === "tied"
                ? "GL matches subledger"
                : tieState === "attention"
                  ? "Rows need review"
                  : "Unavailable"
          }
          loading={tieOut.isLoading}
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
      <TableCard<TieOutRow>
        title="Control tie-out"
        subtitle={`GL vs subledger residuals at ${asOf}`}
        columns={[
          { label: "Side", width: "80px", render: (r) => titleCase(r.side) },
          { label: "Control account", width: "110px", render: (r) => r.account_number },
          { label: "Currency", width: "80px", render: (r) => r.currency },
          {
            label: "GL balance",
            width: "130px",
            align: "right",
            render: (r) => displayMoney(r.gl_balance),
          },
          {
            label: "Subledger",
            width: "130px",
            align: "right",
            render: (r) => displayMoney(r.subledger_residual),
          },
          {
            label: "Held",
            width: "110px",
            align: "right",
            render: (r) => displayMoney(r.settlement_held),
          },
          {
            label: "Difference",
            width: "110px",
            align: "right",
            render: (r) => (
              <Badge tone={r.difference?.trim() === "0.0000" ? "success" : "danger"}>
                {displayMoney(r.difference)}
              </Badge>
            ),
          },
        ]}
        rows={tieRows}
        getKey={(r) => `${r.side}-${r.account_id}-${r.currency}`}
        loading={scope.loading || tieOut.isLoading}
        error={scope.error || tieOut.error ? (scope.error ?? queryError(tieOut.error)) : null}
        onRetry={() => void tieOut.refetch()}
        emptyTitle="No control accounts"
        emptyBody="No AR/AP control reconciliation rows for this book."
        footer={
          tieOut.data && tieOut.data.gaps.length > 0 ? (
            <div style={{ display: "grid", gap: 4 }}>
              {tieOut.data.gaps.map((g, i) => (
                <Badge key={i} tone={statusTone("warning")}>
                  {`${g.role}: ${g.reason}`}
                </Badge>
              ))}
            </div>
          ) : undefined
        }
      />
    </Workbench>
  );
}
