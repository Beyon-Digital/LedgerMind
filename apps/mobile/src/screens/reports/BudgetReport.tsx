//! A budget against the books, account by account. Budgets are made on the web;
//! here one is chosen and read. Variances and which way is good are the server's.

import React, { useState } from "react";
import { View } from "react-native";
import { useQuery } from "@tanstack/react-query";
import {
  BUDGET_OUTCOME_WORDS,
  budgets,
  formatMoney,
  type BudgetCell,
  type BudgetPeriod,
  type BudgetSummary,
  type BudgetVsActual,
} from "@finops/api-client";
import {
  Beside,
  CardShell,
  Divider,
  EmptyState,
  MoneyText,
  Notice,
  NText,
  RecordTable,
  RowSkeleton,
  useTheme,
  useWideLayout,
} from "@finops/ui-native";

import { today } from "../../components/command-sheet";
import { SearchPicker } from "../../components/search-picker";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import { isZeroMoney } from "../money/model";
import { useReportFile, type OfferFile } from "./ShareReport";

const STATUS: Record<BudgetSummary["status"], string> = {
  DRAFT: "Draft",
  ACTIVE: "Active",
  RETIRED: "Retired",
};

/** The one a person most likely means: in use now, else in use, else the first. */
export function usualBudget(
  list: readonly BudgetSummary[],
  day: string,
): BudgetSummary | undefined {
  const active = list.filter((b) => b.status === "ACTIVE");
  return (
    active.find((b) => b.start_date <= day && day <= b.end_date) ??
    active[0] ??
    list[0]
  );
}

/** How many of the year's periods have begun: a whole year's budget against part
 * of a year's books would make every account look under. */
export function periodsSoFar(
  periods: readonly BudgetPeriod[],
  day: string,
): number {
  const begun = periods.filter((period) => period.start <= day).length;
  return begun === 0 ? periods.length : begun;
}

const MONTHS = "Jan Feb Mar Apr May Jun Jul Aug Sep Oct Nov Dec".split(" ");
const periodName = ({ start, name }: BudgetPeriod) => {
  const [year, month] = start.split("-");
  return MONTHS[Number(month) - 1]
    ? `${MONTHS[Number(month) - 1]} ${year}`
    : name;
};

/** `Unfavourable: ₹200.00 over (20%)`. */
export function varianceWords(cell: BudgetCell, currency: string): string {
  if (isZeroMoney(cell.variance)) return BUDGET_OUTCOME_WORDS[cell.outcome];
  const under = cell.variance.startsWith("-");
  const amount = formatMoney(cell.variance.replace(/^-/, ""), currency);
  const share = cell.variance_percent ? ` (${cell.variance_percent}%)` : "";
  return `${BUDGET_OUTCOME_WORDS[cell.outcome]}: ${amount} ${under ? "under" : "over"}${share}`;
}

interface Line {
  id: string;
  name: string;
  cell: BudgetCell;
  strong?: boolean;
}

function Lines({
  title,
  lines,
  currency,
}: {
  title: string;
  lines: readonly Line[];
  currency: string;
}): React.JSX.Element {
  const { colors } = useTheme();
  const wide = useWideLayout();
  const money = (value: string) => formatMoney(value, currency);
  const tone = (cell: BudgetCell) =>
    cell.outcome === "UNFAVOURABLE"
      ? colors.dangerDefault
      : cell.outcome === "FAVOURABLE"
        ? colors.positiveDefault
        : colors.textSecondary;
  return (
    <CardShell icon="chart" title={title}>
      {wide ? (
        <RecordTable
          accessibilityLabel={title}
          rows={lines}
          rowId={(line) => line.id}
          columns={[
            { id: "name", label: "Account", flex: 2, cell: (l) => l.name },
            {
              id: "budget",
              label: "Budget",
              numeric: true,
              cell: (l) => money(l.cell.budget),
            },
            {
              id: "actual",
              label: "Actual",
              numeric: true,
              cell: (l) => money(l.cell.actual),
            },
            {
              id: "variance",
              label: "Against budget",
              flex: 2.5,
              cell: (l) => varianceWords(l.cell, currency),
              // Wraps, so the figure in it is never cut.
              render: (l) => (
                <NText variant="small" color={colors.textSecondary}>
                  {varianceWords(l.cell, currency)}
                </NText>
              ),
            },
          ]}
        />
      ) : (
        lines.map((line, index) => (
          <View key={line.id} style={{ gap: 2 }}>
            {index > 0 ? <Divider style={{ marginVertical: 10 }} /> : null}
            <Beside
              end={
                <MoneyText
                  amount={line.cell.actual}
                  currency={currency}
                  color={colors.textPrimary}
                />
              }
            >
              <NText
                variant={line.strong ? "strong" : "body"}
                color={colors.textPrimary}
              >
                {line.name}
              </NText>
            </Beside>
            <NText variant="small" color={colors.textSecondary}>
              {`Budget ${money(line.cell.budget)}`}
            </NText>
            <NText variant="small" color={tone(line.cell)}>
              {varianceWords(line.cell, currency)}
            </NText>
          </View>
        ))
      )}
    </CardShell>
  );
}

function Comparison({ data }: { data: BudgetVsActual }): React.JSX.Element {
  const { colors } = useTheme();
  const of = (type: "REVENUE" | "EXPENSE") =>
    data.accounts
      .filter((account) => account.account_type === type)
      .map((account) => ({
        id: account.account_id,
        name: `${account.account_number} · ${account.account_name}`,
        cell: account.total,
      }));
  const total = (name: string, cell: BudgetCell): Line => ({
    id: name,
    name,
    cell,
    strong: true,
  });
  return (
    <>
      <Lines
        title="Income"
        currency={data.currency}
        lines={[
          ...of("REVENUE"),
          total("Total income", data.totals.revenue.total),
        ]}
      />
      <Lines
        title="Spending"
        currency={data.currency}
        lines={[
          ...of("EXPENSE"),
          total("Total spending", data.totals.expense.total),
        ]}
      />
      <Lines
        title="Result"
        currency={data.currency}
        lines={[total("Net income", data.totals.net.total)]}
      />
      <NText variant="caption" color={colors.textTertiary}>
        By accounting date, in the books’ currency
      </NText>
    </>
  );
}

export function BudgetReport({
  offer,
}: {
  offer: OfferFile;
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const root = [...workspaceKeys.reports(tenant), "budgets"];
  const list = useQuery({
    queryKey: [...root, "list"],
    staleTime: stale.reports,
    queryFn: ({ signal }) => budgets.list({ signal }),
  });
  const [chosen, setChosen] = useState("");
  const [from, setFrom] = useState<number | null>(null);
  const [to, setTo] = useState<number | null>(null);
  const budget =
    list.data?.find((b) => b.budget_id === chosen) ??
    usualBudget(list.data ?? [], today());
  const id = budget?.budget_id ?? "";
  // The whole year says which periods there are to choose from.
  const year = useQuery({
    queryKey: [...root, id, budget?.revision, "year"],
    staleTime: stale.reports,
    enabled: id !== "",
    queryFn: ({ signal }) => budgets.compare({ budget_id: id }, { signal }),
  });
  const periods = year.data?.periods ?? [];
  const first = from ?? 1;
  const last = to ?? periodsSoFar(periods, today());
  const whole = first === 1 && last === periods.length;
  const range = useQuery({
    queryKey: [...root, id, budget?.revision, first, last],
    staleTime: stale.reports,
    enabled: periods.length > 0 && !whole,
    queryFn: ({ signal }) =>
      budgets.compare(
        { budget_id: id, from_period: first, to_period: last },
        { signal },
      ),
  });
  const data = whole ? year.data : range.data;
  useReportFile(
    offer,
    data && data.accounts.length > 0
      ? {
          report: "budget_vs_actual",
          budget_id: id,
          from_period: String(first),
          to_period: String(last),
        }
      : null,
  );
  const failed = list.error ?? year.error ?? (whole ? null : range.error);
  if (failed) return <Notice tone="danger">{queryError(failed)}</Notice>;
  if (list.data && !budget)
    return (
      <EmptyState
        icon="chart"
        title="No budgets yet"
        body="Budgets are made on the web."
      />
    );
  const options = periods.map((period, index) => ({
    value: String(index + 1),
    label: periodName(period),
  }));
  return (
    <View style={{ gap: 14 }}>
      {(list.data ?? []).length > 1 ? (
        <SearchPicker
          label="Budget"
          placeholder="Choose a budget"
          value={id}
          options={(list.data ?? []).map((b) => ({
            value: b.budget_id,
            label: b.name,
            subtitle: `${b.fiscal_year} · ${STATUS[b.status]}`,
          }))}
          onChange={(next) => {
            setChosen(next);
            setFrom(null);
            setTo(null);
          }}
        />
      ) : null}
      {periods.length > 1 ? (
        <View style={{ flexDirection: "row", gap: 10 }}>
          <View style={{ flex: 1 }}>
            <SearchPicker
              label="From"
              placeholder="From"
              value={String(first)}
              options={options.filter((o) => Number(o.value) <= last)}
              onChange={(next) => setFrom(Number(next))}
            />
          </View>
          <View style={{ flex: 1 }}>
            <SearchPicker
              label="To"
              placeholder="To"
              value={String(last)}
              options={options.filter((o) => Number(o.value) >= first)}
              onChange={(next) => setTo(Number(next))}
            />
          </View>
        </View>
      ) : null}
      {data ? (
        data.accounts.length > 0 ? (
          <Comparison data={data} />
        ) : (
          <EmptyState icon="chart" title="Nothing in this budget" />
        )
      ) : (
        <View>
          <RowSkeleton />
          <RowSkeleton />
        </View>
      )}
    </View>
  );
}
