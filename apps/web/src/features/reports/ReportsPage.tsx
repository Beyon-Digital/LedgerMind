//! `screen.report` — the financial statements and the receivable and payable
//! reports, cash flow and budget against actual. Every report shares one period
//! control, one table renderer and one export the server makes, and every report has a loading, empty, error and no-access state.
//! The statements read the primary book, so there is no book selector: a control
//! that cannot scope the numbers is worse than none.

import { useInfiniteQuery, useMutation, useQuery } from "@tanstack/react-query";
import { Calculator, Download, FileText, Printer } from "@finops/ui/icons";
import { useState } from "react";

import {
  ApiError,
  budgetTable,
  budgets,
  cashFlowTable,
  reports,
  type BudgetVsActual,
  type ReportFileRequest,
  type ReportFormat,
} from "@finops/api-client";
import type { IconName } from "@finops/icons";
import {
  Button,
  ChoiceTiles,
  EmptyState,
  EntityPicker,
  Field,
  InlineError,
  Select,
  type PickerItem,
} from "@finops/ui/primitives";
import { PageHeader } from "@finops/ui";

import { HeaderOverflow } from "../../app/HeaderAction";
import { activePrimaryBookId } from "../../lib/finance";
import { getPreferences } from "../../lib/preferences";
import { stale, workspaceKeys } from "../../lib/query";
import { navigate } from "../../lib/router";
import { saveFile } from "../../lib/save-file";
import { useActiveTenant } from "../../lib/ui-hooks";
import { searchParties } from "../suite/api";
import { loadPartyNames, reportReads, type ReportSide } from "./api";
import { BUDGETS_HREF, budgetKeys } from "./budgets/model";
import { CashClasses } from "./CashClasses";
import {
  agingTable,
  balanceTable,
  incomeTable,
  statementTable,
  tieOutTable,
  trialTable,
  type ReportTable,
} from "./model";
import { AsAtControl, PeriodControl, type PeriodValue } from "./PeriodControl";
import {
  describeRange,
  formatDay,
  formatMonth,
  isValidIsoDate,
  presetRange,
  rangeProblem,
  todayIso,
  type DateRange,
} from "./period";
import { ReportSkeleton, ReportTableView } from "./ReportTableView";
import { exportRefusal, pdfCannotDraw } from "./words";
import "./reports-print.css";
import { useBaseCurrency } from "../../lib/base-currency";

type ReportKind =
  | "income"
  | "balance"
  | "trial"
  | "cash-flow"
  | "budget"
  | "ar-aging"
  | "ap-aging"
  | "customer-statement"
  | "vendor-statement"
  | "tie-out";

interface ReportDefinition {
  value: ReportKind;
  title: string;
  icon: IconName;
  /** `range` takes a period, `as-at` one date, `budget` a budget and its periods. */
  period: "range" | "as-at" | "budget";
  columns: number;
  empty: string;
  /** Which date an entry counts on, and in which currency: the statements do
   * not agree yet, so each says. */
  basis?: string;
}

const BY_POSTING = "By posting time, in the currency of each entry";
const BY_DATE = "By accounting date, in the books’ currency";

const REPORTS: readonly ReportDefinition[] = [
  {
    value: "income",
    title: "Profit and loss",
    icon: "trend",
    period: "range",
    columns: 3,
    empty: "Nothing posted this period",
    basis: BY_POSTING,
  },
  {
    value: "balance",
    title: "Balance sheet",
    icon: "accounting",
    period: "as-at",
    columns: 3,
    empty: "No balances at this date",
    basis: BY_POSTING,
  },
  {
    value: "trial",
    title: "Trial balance",
    icon: "book",
    period: "range",
    columns: 5,
    empty: "Nothing posted this period",
    basis: BY_POSTING,
  },
  {
    value: "cash-flow",
    title: "Cash flow",
    icon: "money",
    period: "range",
    columns: 3,
    empty: "No cash moved this period",
    basis: BY_DATE,
  },
  {
    value: "budget",
    title: "Budget against actual",
    icon: "chart",
    period: "budget",
    columns: 7,
    empty: "Nothing budgeted or posted in these periods",
    basis: BY_DATE,
  },
  {
    value: "ar-aging",
    title: "Invoice aging",
    icon: "money-in",
    period: "as-at",
    columns: 8,
    empty: "No outstanding customer invoices",
  },
  {
    value: "ap-aging",
    title: "Bill aging",
    icon: "money-out",
    period: "as-at",
    columns: 8,
    empty: "No outstanding supplier bills",
  },
  {
    value: "customer-statement",
    title: "Customer statement",
    icon: "customers",
    period: "range",
    columns: 5,
    empty: "No customer activity",
  },
  {
    value: "vendor-statement",
    title: "Vendor statement",
    icon: "vendors",
    period: "range",
    columns: 5,
    empty: "No vendor activity",
  },
  {
    value: "tie-out",
    title: "Reconciliation report",
    icon: "link",
    period: "as-at",
    columns: 8,
    empty: "No control accounts",
  },
];

const REPORT_OPTIONS = REPORTS.map((r) => ({ value: r.value, label: r.title, icon: r.icon }));

const NO_ACCESS = "You don't have access to this report.";

function isForbidden(error: unknown): boolean {
  return error instanceof ApiError && (error.kind === "forbidden" || error.status === 403);
}

/** The server's reason without its bracketed code or trailing status. */
function plainReason(error: unknown): string {
  const raw = error instanceof Error ? error.message : "";
  const text = raw
    .replace(/^\[[A-Z0-9_]+\]\s*/, "")
    .replace(/\s*\(\d{3}\)$/, "")
    .trim();
  return text ? `Could not load this report. ${text}` : "Could not load this report.";
}

function sideOf(kind: ReportKind): ReportSide {
  return kind === "ap-aging" || kind === "vendor-statement" ? "AP" : "AR";
}

interface View {
  loading: boolean;
  error: unknown;
  table: ReportTable | null;
  /** Shown instead of a table when an input is missing. */
  prompt: string | null;
  retry: () => void;
  more: { loading: boolean; error: unknown; load: () => void } | null;
}

export function ReportsPage(): React.JSX.Element {
  const tenant = useActiveTenant();
  const base = useBaseCurrency();
  const today = todayIso();
  const file = useMutation({
    mutationFn: async (ask: { request: ReportFileRequest; format: ReportFormat }) => {
      const made = await reports.file(ask.request, ask.format);
      saveFile(made.file_name, made.blob);
    },
  });
  // A link may ask for one report.
  const [kind, setKind] = useState<ReportKind>(
    () =>
      REPORTS.find((r) => r.value === new URLSearchParams(window.location.search).get("report"))
        ?.value ?? "income",
  );
  const [period, setPeriod] = useState<PeriodValue>({
    preset: "this-month",
    customStart: "",
    customEnd: "",
  });
  const [asAt, setAsAt] = useState(today);
  const [party, setParty] = useState<PickerItem | null>(null);

  const [chosenBudget, setChosenBudget] = useState<string | null>(null);
  const [fromPeriod, setFromPeriod] = useState<string | null>(null);
  const [toPeriod, setToPeriod] = useState<string | null>(null);

  const definition = REPORTS.find((r) => r.value === kind) ?? REPORTS[0]!;
  const side = sideOf(kind);

  const preferences = useQuery({
    queryKey: workspaceKeys.preferences(tenant),
    staleTime: stale.tenants,
    queryFn: ({ signal }) => getPreferences({ signal }),
  });
  const fiscalStartMonth = preferences.data?.fiscal_year_start_month ?? 1;
  const needsFiscalYear = period.preset === "this-quarter" || period.preset === "this-fiscal-year";
  const waitingForPreferences = needsFiscalYear && preferences.isLoading;

  const range: DateRange | null =
    period.preset === "custom"
      ? rangeProblem(period.customStart, period.customEnd) === null
        ? { start: period.customStart, end: period.customEnd }
        : null
      : waitingForPreferences
        ? null
        : presetRange(period.preset, today, fiscalStartMonth);
  const asAtValid = isValidIsoDate(asAt);

  const changePeriod = (next: PeriodValue) => {
    if (next.preset === "custom" && period.preset !== "custom" && next.customStart === "") {
      // Start the custom range from the period the person was already looking at.
      const current = presetRange(period.preset, today, fiscalStartMonth);
      setPeriod({ ...next, customStart: current.start, customEnd: current.end });
      return;
    }
    setPeriod(next);
  };

  const changeReport = (next: ReportKind) => {
    setKind(next);
    setParty(null);
    file.reset();
  };

  const reportsKey = workspaceKeys.reports(tenant);
  const isRange = definition.period === "range";

  const income = useQuery({
    queryKey: [...workspaceKeys.incomeStatement(tenant), range],
    staleTime: stale.reports,
    enabled: kind === "income" && range !== null,
    queryFn: ({ signal }) => reportReads.incomeStatement(range!, { signal }),
  });
  const trial = useQuery({
    queryKey: [...workspaceKeys.trialBalance(tenant), range],
    staleTime: stale.reports,
    enabled: kind === "trial" && range !== null,
    queryFn: ({ signal }) => reportReads.trialBalance(range!, { signal }),
  });
  const balance = useQuery({
    queryKey: [...workspaceKeys.balanceSheet(tenant), asAt],
    staleTime: stale.reports,
    enabled: kind === "balance" && asAtValid,
    queryFn: ({ signal }) => reportReads.balanceSheet(asAt, { signal }),
  });
  // Same cache entry as usePrimaryBook(), but only fetched for the one report that needs a book.
  const primaryBook = useQuery({
    queryKey: workspaceKeys.financeBook(),
    staleTime: stale.accounts,
    enabled: kind === "tie-out",
    queryFn: ({ signal }) => activePrimaryBookId({ signal }),
  });
  const tieOut = useQuery({
    queryKey: [...reportsKey, "control-tie-out", primaryBook.data ?? "none", asAt],
    staleTime: stale.reports,
    enabled: kind === "tie-out" && asAtValid && primaryBook.data != null,
    queryFn: ({ signal }) => reportReads.tieOut(primaryBook.data!, asAt, { signal }),
  });

  const cashFlow = useQuery({
    queryKey: [...reportsKey, "cash-flow", range],
    staleTime: stale.reports,
    enabled: kind === "cash-flow" && range !== null,
    queryFn: ({ signal }) => reports.cashFlow(range!, { signal }),
  });
  const isBudget = kind === "budget";
  const budgetList = useQuery({
    queryKey: budgetKeys.list(tenant),
    staleTime: stale.reports,
    enabled: isBudget,
    queryFn: ({ signal }) => budgets.list({ signal }),
  });
  // The one in force first, else the newest.
  const budget =
    budgetList.data?.find((b) => b.budget_id === chosenBudget) ??
    budgetList.data?.find((b) => b.status === "ACTIVE") ??
    budgetList.data?.[0] ??
    null;
  const comparison = useQuery<BudgetVsActual>({
    queryKey: [...budgetKeys.all(tenant), "compare", budget?.budget_id, fromPeriod, toPeriod],
    staleTime: stale.reports,
    enabled: isBudget && budget !== null,
    placeholderData: (previous) =>
      previous?.budget_id === budget?.budget_id ? previous : undefined,
    queryFn: ({ signal }) =>
      budgets.compare(
        {
          budget_id: budget!.budget_id,
          ...(fromPeriod ? { from_period: Number(fromPeriod) } : {}),
          ...(toPeriod ? { to_period: Number(toPeriod) } : {}),
        },
        { signal },
      ),
  });
  // The year's periods, whichever of them the comparison covers.
  const budgetYear = useQuery({
    queryKey: budgetKeys.one(tenant, budget?.budget_id ?? "none"),
    staleTime: stale.reports,
    enabled: isBudget && budget !== null,
    queryFn: ({ signal }) => budgets.get(budget!.budget_id, undefined, { signal }),
  });
  const yearPeriods = (budgetYear.data?.periods ?? []).map((p, index) => ({
    value: String(index + 1),
    label: formatMonth(p.start, p.end),
  }));

  const isAging = kind === "ar-aging" || kind === "ap-aging";
  const aging = useInfiniteQuery({
    queryKey: [...reportsKey, "aging", side, asAt],
    staleTime: stale.reports,
    enabled: isAging && asAtValid,
    initialPageParam: null as string | null,
    queryFn: ({ pageParam, signal }) =>
      reportReads.aging(side, { asOf: asAt, cursor: pageParam }, { signal }),
    getNextPageParam: (last) => (last.page.has_more ? last.page.next_cursor : undefined),
  });
  const partyNames = useQuery({
    queryKey: [...reportsKey, "party-names", side],
    staleTime: stale.reports,
    enabled: isAging,
    queryFn: ({ signal }) => loadPartyNames(side === "AR" ? "CUSTOMER" : "VENDOR", { signal }),
  });

  const isStatement = kind === "customer-statement" || kind === "vendor-statement";
  const statement = useInfiniteQuery({
    queryKey: [...reportsKey, "statement", side, party?.id ?? "none", range],
    staleTime: stale.reports,
    enabled: isStatement && party !== null && range !== null,
    initialPageParam: null as string | null,
    queryFn: ({ pageParam, signal }) =>
      reportReads.statement(
        side,
        { partyId: party!.id, from: range!.start, to: range!.end, cursor: pageParam },
        { signal },
      ),
    getNextPageParam: (last) => (last.page.has_more ? last.page.next_cursor : undefined),
  });

  const view = ((): View => {
    const inputPrompt = isBudget
      ? null
      : isRange
        ? range === null && !waitingForPreferences
          ? "Enter start and end dates"
          : null
        : !asAtValid
          ? "Enter a date"
          : null;
    const base = { prompt: inputPrompt, more: null } as const;
    switch (kind) {
      case "income":
        return {
          ...base,
          loading: waitingForPreferences || income.isLoading,
          error: income.error,
          table: income.data ? incomeTable(income.data) : null,
          retry: () => void income.refetch(),
        };
      case "trial":
        return {
          ...base,
          loading: waitingForPreferences || trial.isLoading,
          error: trial.error,
          table: trial.data ? trialTable(trial.data) : null,
          retry: () => void trial.refetch(),
        };
      case "balance":
        return {
          ...base,
          loading: balance.isLoading,
          error: balance.error,
          table: balance.data ? balanceTable(balance.data) : null,
          retry: () => void balance.refetch(),
        };
      case "cash-flow":
        return {
          ...base,
          loading: waitingForPreferences || cashFlow.isLoading,
          error: cashFlow.error,
          table: cashFlow.data ? cashFlowTable(cashFlow.data) : null,
          retry: () => void cashFlow.refetch(),
        };
      case "budget":
        return {
          prompt: budgetList.data?.length === 0 ? "No budgets yet" : null,
          loading: budgetList.isLoading || comparison.isLoading,
          error: budgetList.error ?? comparison.error,
          table: comparison.data ? budgetTable(comparison.data) : null,
          retry: () => void (budgetList.error ? budgetList.refetch() : comparison.refetch()),
          more: null,
        };
      case "tie-out":
        return {
          ...base,
          prompt:
            inputPrompt ??
            (!primaryBook.isLoading && primaryBook.data == null ? "No active book yet" : null),
          loading: primaryBook.isLoading || tieOut.isLoading,
          error: primaryBook.error ?? tieOut.error,
          table: tieOut.data ? tieOutTable(tieOut.data) : null,
          retry: () => void (primaryBook.error ? primaryBook.refetch() : tieOut.refetch()),
        };
      case "ar-aging":
      case "ap-aging":
        return {
          prompt: inputPrompt,
          loading: aging.isLoading || partyNames.isLoading,
          error: aging.error,
          table: aging.data ? agingTable(aging.data.pages, partyNames.data ?? new Map()) : null,
          retry: () => void aging.refetch(),
          more: aging.hasNextPage
            ? {
                loading: aging.isFetchingNextPage,
                error: aging.isFetchNextPageError ? aging.error : null,
                load: () => void aging.fetchNextPage(),
              }
            : null,
        };
      case "customer-statement":
      case "vendor-statement":
        return {
          prompt:
            inputPrompt ??
            (party === null
              ? `No ${kind === "customer-statement" ? "customer" : "vendor"} selected`
              : null),
          loading: waitingForPreferences || statement.isLoading,
          error: statement.error,
          table: statement.data ? statementTable(statement.data.pages) : null,
          retry: () => void statement.refetch(),
          more: statement.hasNextPage
            ? {
                loading: statement.isFetchingNextPage,
                error: statement.isFetchNextPageError ? statement.error : null,
                load: () => void statement.fetchNextPage(),
              }
            : null,
        };
    }
  })();

  const subtitle = (() => {
    if (isBudget) {
      if (!budget || !comparison.data) return budget?.name;
      return `${budget.name}, ${describeRange(comparison.data)}`;
    }
    const when = isRange ? (range ? describeRange(range) : null) : `As at ${formatDay(asAt)}`;
    if (isStatement && party) return [party.label, when].filter(Boolean).join(", ");
    return when ?? undefined;
  })();

  const canExport = view.table !== null && !view.loading && view.error == null && !file.isPending;
  /** What the file covers: the same as the screen, and always all of it. */
  const request = ((): ReportFileRequest | null => {
    switch (kind) {
      case "income":
        return range && { report: "income_statement", ...range };
      case "trial":
        return range && { report: "trial_balance", ...range };
      case "cash-flow":
        return range && { report: "cash_flow", ...range };
      case "balance":
        return { report: "balance_sheet", as_of: asAt };
      case "ar-aging":
        return { report: "ar_aging", as_of: asAt };
      case "ap-aging":
        return { report: "ap_aging", as_of: asAt };
      case "tie-out":
        return { report: "control_tie_out", as_of: asAt };
      case "customer-statement":
      case "vendor-statement":
        return (
          range &&
          party && {
            report: kind === "customer-statement" ? "customer_statement" : "vendor_statement",
            ...range,
            party_id: party.id,
          }
        );
      case "budget":
        return (
          budget && {
            report: "budget_vs_actual",
            budget_id: budget.budget_id,
            ...(fromPeriod ? { from_period: fromPeriod } : {}),
            ...(toPeriod ? { to_period: toPeriod } : {}),
          }
        );
    }
  })();
  const exportFile = (format: ReportFormat) => {
    if (request) file.mutate({ request, format });
  };
  /** A failure belongs to the report it was asked for, not the next one. */
  const failed =
    file.error && JSON.stringify(file.variables?.request) === JSON.stringify(request)
      ? file.error
      : null;

  const searchStatementParties = (query: string, signal: AbortSignal): Promise<PickerItem[]> =>
    searchParties(
      { q: query || undefined, role: side === "AR" ? "CUSTOMER" : "VENDOR", limit: 20 },
      { signal },
    ).then((page) =>
      page.items.map((p) => ({
        id: p.party_id,
        label: p.display_name,
        detail: p.email ?? undefined,
      })),
    );

  return (
    <div className="reports-page flex flex-col gap-6">
      <PageHeader
        title={definition.title}
        subtitle={subtitle}
        actions={
          <HeaderOverflow
            actions={[
              ...(isBudget ? [{ icon: Calculator, label: "Budgets", href: BUDGETS_HREF }] : []),
              {
                icon: Printer,
                label: "Print",
                onClick: () => window.print(),
                disabled: !canExport,
              },
              {
                icon: Download,
                label: "Export CSV",
                onClick: () => exportFile("csv"),
                disabled: !canExport,
              },
              {
                icon: FileText,
                label: "Export PDF",
                onClick: () => exportFile("pdf"),
                disabled: !canExport,
              },
            ]}
          />
        }
      />

      <div className="reports-no-print flex max-w-reading flex-col gap-2">
        <span className="text-sm font-medium text-text">Report</span>
        <ChoiceTiles<ReportKind>
          layout="bar"
          label="Report"
          value={kind}
          options={REPORT_OPTIONS}
          onChange={changeReport}
          className="lg:grid-cols-4"
        />
      </div>
      {file.isPending ? (
        <p role="status" className="reports-no-print text-sm text-text-2">
          Making the file…
        </p>
      ) : failed ? (
        <div className="reports-no-print max-w-reading">
          <InlineError
            message={exportRefusal(failed)}
            action={
              pdfCannotDraw(failed) ? (
                <Button size="compact" onClick={() => exportFile("csv")}>
                  Export CSV
                </Button>
              ) : undefined
            }
          />
        </div>
      ) : null}

      <div className="reports-no-print grid items-start gap-4 sm:grid-cols-3">
        {isStatement ? (
          <Field label={kind === "customer-statement" ? "Customer" : "Vendor"}>
            {(control) => (
              <EntityPicker
                id={control.id}
                aria-describedby={control["aria-describedby"]}
                key={kind}
                value={party}
                onChange={setParty}
                search={searchStatementParties}
                placeholder={
                  kind === "customer-statement" ? "Choose a customer" : "Choose a vendor"
                }
                searchPlaceholder="Search by name"
                emptyText={
                  kind === "customer-statement" ? "No customers found" : "No vendors found"
                }
              />
            )}
          </Field>
        ) : null}
        {isBudget ? (
          budgetList.data?.length ? (
            <>
              <Field label="Budget">
                {(control) => (
                  <Select
                    id={control.id}
                    value={budget?.budget_id ?? null}
                    onValueChange={(next) => {
                      setChosenBudget(next);
                      setFromPeriod(null);
                      setToPeriod(null);
                    }}
                    options={budgetList.data.map((b) => ({
                      value: b.budget_id,
                      label: `${b.name} · ${b.fiscal_year}`,
                    }))}
                  />
                )}
              </Field>
              <Field label="From">
                {(control) => (
                  <Select
                    id={control.id}
                    value={fromPeriod ?? "1"}
                    onValueChange={(next) => {
                      setFromPeriod(next);
                      // The range never runs backwards.
                      if (toPeriod && Number(toPeriod) < Number(next)) setToPeriod(next);
                    }}
                    options={yearPeriods}
                  />
                )}
              </Field>
              <Field label="To">
                {(control) => (
                  <Select
                    id={control.id}
                    value={toPeriod ?? (yearPeriods.at(-1)?.value || null)}
                    onValueChange={setToPeriod}
                    options={yearPeriods.filter(
                      (p) => Number(p.value) >= Number(fromPeriod ?? "1"),
                    )}
                  />
                )}
              </Field>
            </>
          ) : null
        ) : isRange ? (
          <PeriodControl value={period} onChange={changePeriod} />
        ) : (
          <AsAtControl value={asAt} onChange={setAsAt} />
        )}
      </div>

      <section
        aria-label={definition.title}
        aria-busy={view.loading}
        className="flex flex-col gap-4"
      >
        {view.prompt ? (
          <EmptyState
            icon={
              isBudget || (isStatement && party === null)
                ? definition.icon
                : view.prompt === "No active book yet"
                  ? "book"
                  : "calendar"
            }
            message={view.prompt}
            action={
              isBudget ? (
                <Button variant="primary" onClick={() => navigate(`${BUDGETS_HREF}/new`)}>
                  New budget
                </Button>
              ) : undefined
            }
          />
        ) : view.loading ? (
          <ReportSkeleton columns={definition.columns} />
        ) : view.error != null ? (
          isForbidden(view.error) ? (
            <InlineError message={NO_ACCESS} />
          ) : (
            <InlineError
              message={plainReason(view.error)}
              action={
                <Button size="compact" onClick={view.retry}>
                  Try again
                </Button>
              }
            />
          )
        ) : view.table === null ? (
          <EmptyState icon={definition.icon} message={definition.empty} />
        ) : (
          <>
            {kind === "cash-flow" && cashFlow.data && !cashFlow.data.reconciles ? (
              <InlineError message="These books do not balance, so this statement does not either. Check the trial balance." />
            ) : null}
            <ReportTableView
              table={view.table}
              label={definition.title}
              currency={
                kind === "cash-flow"
                  ? (cashFlow.data?.currency ?? base)
                  : isBudget
                    ? (comparison.data?.currency ?? base)
                    : base
              }
            />
            {definition.basis ? <p className="text-sm text-text-2">{definition.basis}</p> : null}
            {kind === "cash-flow" && cashFlow.data ? (
              <CashClasses statement={cashFlow.data} />
            ) : null}
            {view.more ? (
              <div className="reports-no-print flex flex-wrap items-center gap-3">
                <Button onClick={view.more.load} pending={view.more.loading}>
                  Load more
                </Button>
                {view.more.error != null ? (
                  <InlineError message={plainReason(view.more.error)} />
                ) : null}
              </div>
            ) : null}
          </>
        )}
      </section>
    </div>
  );
}
