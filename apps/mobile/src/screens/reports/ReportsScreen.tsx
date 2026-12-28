import React, { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import {
  CardShell,
  FilterChips,
  FinancialReport,
  FormField,
  MetricCard,
  Notice,
  NText,
  useTheme,
  type ReportRow,
} from "@finops/ui-native";
import type { IconName } from "@finops/icons";

import { accountingApi } from "../../lib/api";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { ScreenShell } from "../../components/shell";
import { RowsSkeleton } from "../../components/skeletons";
import { formatMoney } from "@finops/api-client";
import { useBaseCurrency } from "../../lib/base-currency";
import { AgingReport } from "./AgingReport";
import { PartyStatement } from "./PartyStatement";
import { TieOutReport } from "./TieOutReport";
import { today } from "../../components/command-sheet";
import { DateField } from "../../components/date-field";
import type { ReportFileRequest } from "../../lib/report-file";
import { BudgetReport } from "./BudgetReport";
import { CashFlow } from "./CashFlow";
import { PeriodPicker, usePeriod } from "./period";
import { ShareReport } from "./ShareReport";

type ReportKind =
  | "income"
  | "balance"
  | "trial"
  | "cash-flow"
  | "budget"
  | "receivables"
  | "payables"
  | "statement"
  | "tie-out";

const KINDS: { value: ReportKind; label: string; icon: IconName }[] = [
  { value: "income", label: "P&L", icon: "trend" },
  { value: "balance", label: "Balance sheet", icon: "accounting" },
  { value: "trial", label: "Trial balance", icon: "book" },
  { value: "cash-flow", label: "Cash flow", icon: "chart" },
  { value: "budget", label: "Budget", icon: "wallet" },
  { value: "receivables", label: "Owed to you", icon: "money-in" },
  { value: "payables", label: "To pay", icon: "money-out" },
  { value: "statement", label: "Statements", icon: "document" },
  { value: "tie-out", label: "Control accounts", icon: "link" },
];

/** Which date an entry counts on, and in which currency. The web's words. */
const BY_DATE = "By accounting date, in the books’ currency";

export function ReportsScreen(): React.JSX.Element {
  const { colors } = useTheme();
  const tenant = useActiveTenant();
  const base = useBaseCurrency();
  const [kind, setKind] = useState<ReportKind>("income");
  const ledger = kind === "income" || kind === "balance" || kind === "trial";
  const period = usePeriod();
  const { range } = period;
  const [asOf, setAsOf] = useState(() => today());
  const ranged = range.start !== "" && range.start <= range.end;
  const income = useQuery({
    queryKey: [...workspaceKeys.incomeStatement(tenant), range],
    staleTime: stale.reports,
    enabled: kind === "income" && ranged,
    queryFn: ({ signal }) =>
      accountingApi.incomeStatement({ ...range, signal }),
  });
  const balance = useQuery({
    queryKey: [...workspaceKeys.balanceSheet(tenant), asOf],
    staleTime: stale.reports,
    enabled: kind === "balance",
    queryFn: ({ signal }) =>
      accountingApi.balanceSheet({ as_of: asOf, signal }),
  });
  const trial = useQuery({
    queryKey: [...workspaceKeys.trialBalance(tenant), range],
    staleTime: stale.reports,
    enabled: kind === "trial" && ranged,
    queryFn: ({ signal }) => accountingApi.trialBalance({ ...range, signal }),
  });
  const read =
    kind === "income" ? income : kind === "balance" ? balance : trial;
  const loading = read.isLoading;
  const error = read.error ? queryError(read.error) : "";
  const days = `${shortDate(range.start)} to ${shortDate(range.end)}`;
  const [offered, setOffered] = useState<ReportFileRequest | null>(null);
  const [sharing, setSharing] = useState(false);

  interface ReportSectionSpec {
    name: string;
    rows: ReportRow[];
    total?: string[];
    totalName?: string;
  }
  interface ReportSpec {
    title: string;
    subtitle: string;
    columns: string[];
    sections: ReportSectionSpec[];
    totals?: string[];
    totalsName?: string;
    balanced?: boolean;
  }

  let report: ReportSpec | null = null;
  if (kind === "income" && income.data) {
    report = {
      title: "Profit & loss",
      subtitle: days,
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
      totalsName: "Net income",
    };
  } else if (kind === "balance" && balance.data) {
    report = {
      title: "Balance sheet",
      subtitle: `As of ${shortDate(asOf)}`,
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
      totalsName: "Liabilities and equity",
      balanced: balance.data.balanced,
    };
  } else if (kind === "trial" && trial.data) {
    report = {
      title: "Trial balance",
      subtitle: days,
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
          totalName: "Total debits",
        },
      ],
      totals: [trial.data.total_credits],
      totalsName: "Total credits",
      balanced: trial.data.balanced,
    };
  }

  const rowsIn = report?.sections.some((s) => s.rows.length > 0) ?? false;
  // The other reports offer theirs from inside, as they load.
  const file: ReportFileRequest | null = !ledger
    ? offered
    : !rowsIn
      ? null
      : kind === "balance"
        ? { report: "balance_sheet", as_of: asOf }
        : {
            report: kind === "income" ? "income_statement" : "trial_balance",
            ...range,
          };

  return (
    <ScreenShell
      route="/reports"
      measure="list"
      title="Reports"
      headerActions={
        file
          ? [
              {
                icon: "share",
                label: "Share this report",
                onPress: () => setSharing(true),
              },
            ]
          : []
      }
    >
      <ShareReport
        request={file}
        open={sharing}
        onClose={() => setSharing(false)}
      />
      <FilterChips options={KINDS} value={kind} onChange={setKind} />
      {kind === "income" || kind === "trial" || kind === "cash-flow" ? (
        <PeriodPicker period={period} />
      ) : null}
      {kind === "balance" ? (
        <FormField label="As of">
          <DateField value={asOf} onChange={setAsOf} />
        </FormField>
      ) : null}
      {kind === "cash-flow" ? (
        <CashFlow range={range} offer={setOffered} />
      ) : null}
      {kind === "budget" ? <BudgetReport offer={setOffered} /> : null}
      {kind === "receivables" || kind === "payables" ? (
        <AgingReport
          key={kind}
          side={kind === "receivables" ? "AR" : "AP"}
          offer={setOffered}
        />
      ) : null}
      {kind === "statement" ? <PartyStatement offer={setOffered} /> : null}
      {kind === "tie-out" ? <TieOutReport offer={setOffered} /> : null}
      {ledger ? (
        <>
          {kind === "income" && income.data ? (
            <MetricCard
              icon="trend"
              label="Net income"
              value={formatMoney(income.data.net_income, base)}
              footer={days}
              tone="accent"
            />
          ) : null}
          {kind === "balance" && balance.data ? (
            <MetricCard
              icon="assets"
              label="Total assets"
              value={formatMoney(balance.data.assets.total, base)}
              footer={`As of ${shortDate(asOf)}`}
              tone="accent"
            />
          ) : null}
          {report?.balanced === false ? (
            <Notice tone="warning">The two sides do not agree.</Notice>
          ) : null}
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
              totalsName={report.totalsName}
              currency={base}
              basis={BY_DATE}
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
              {loading ? (
                <RowsSkeleton label="Loading the report" rows={6} />
              ) : (
                <NText variant="small" color={colors.textTertiary}>
                  No data for this statement yet.
                </NText>
              )}
            </CardShell>
          )}
        </>
      ) : null}
    </ScreenShell>
  );
}
