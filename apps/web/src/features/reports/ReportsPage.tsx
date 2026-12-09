//! `screen.report` — the financial statements and the receivable and payable
//! reports. Every report shares one period control, one table renderer and one
//! CSV export, and every report has a loading, empty, error and no-access state.
//! The statements read the primary book, so there is no book selector: a control
//! that cannot scope the numbers is worse than none.

import { useInfiniteQuery, useQuery } from "@tanstack/react-query";
import { Download, Printer } from "@finops/ui/icons";
import { useState } from "react";

import { ApiError } from "@finops/api-client";
import type { IconName } from "@finops/icons";
import {
  Button,
  ChoiceTiles,
  EmptyState,
  EntityPicker,
  Field,
  InlineError,
  type PickerItem,
} from "@finops/ui/primitives";
import { PageHeader } from "@finops/ui";

import { HeaderAction } from "../../app/HeaderAction";
import { activePrimaryBookId } from "../../lib/finance";
import { getPreferences } from "../../lib/preferences";
import { stale, workspaceKeys } from "../../lib/query";
import { useActiveTenant } from "../../lib/ui-hooks";
import { searchParties } from "../suite/api";
import { loadPartyNames, reportReads, type ReportSide } from "./api";
import { csvFileName, downloadCsv, tableToCsv } from "./csv";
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
  isValidIsoDate,
  presetRange,
  rangeProblem,
  todayIso,
  type DateRange,
} from "./period";
import { ReportSkeleton, ReportTableView } from "./ReportTableView";
import "./reports-print.css";
import { useBaseCurrency } from "../../lib/base-currency";

type ReportKind =
  | "income"
  | "balance"
  | "trial"
  | "ar-aging"
  | "ap-aging"
  | "customer-statement"
  | "vendor-statement"
  | "tie-out";

interface ReportDefinition {
  value: ReportKind;
  title: string;
  icon: IconName;
  /** `range` takes a period, `as-at` one date. */
  period: "range" | "as-at";
  columns: number;
  empty: string;
}

const REPORTS: readonly ReportDefinition[] = [
  {
    value: "income",
    title: "Profit and loss",
    icon: "trend",
    period: "range",
    columns: 3,
    empty: "Nothing posted this period",
  },
  {
    value: "balance",
    title: "Balance sheet",
    icon: "accounting",
    period: "as-at",
    columns: 3,
    empty: "No balances at this date",
  },
  {
    value: "trial",
    title: "Trial balance",
    icon: "book",
    period: "range",
    columns: 5,
    empty: "Nothing posted this period",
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
  const [kind, setKind] = useState<ReportKind>("income");
  const [period, setPeriod] = useState<PeriodValue>({
    preset: "this-month",
    customStart: "",
    customEnd: "",
  });
  const [asAt, setAsAt] = useState(today);
  const [party, setParty] = useState<PickerItem | null>(null);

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
    const inputPrompt = isRange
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
    const when = isRange ? (range ? describeRange(range) : null) : `As at ${formatDay(asAt)}`;
    if (isStatement && party) return [party.label, when].filter(Boolean).join(", ");
    return when ?? undefined;
  })();

  const canExport = view.table !== null && !view.loading && view.error == null;
  const exportCsv = () => {
    if (!view.table) return;
    downloadCsv(
      csvFileName(
        definition.title,
        isRange && range ? range : { asOf: asAt },
        isStatement ? (party?.label ?? undefined) : undefined,
      ),
      tableToCsv(view.table),
    );
  };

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
          <>
            <HeaderAction
              icon={Printer}
              label="Print"
              onClick={() => window.print()}
              disabled={!canExport}
            />
            <HeaderAction
              icon={Download}
              label="Export CSV"
              onClick={exportCsv}
              disabled={!canExport}
            />
          </>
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

      <div className="reports-no-print flex flex-wrap items-start gap-4">
        {isStatement ? (
          <Field
            label={kind === "customer-statement" ? "Customer" : "Vendor"}
            className="w-full sm:w-56"
          >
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
        {isRange ? (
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
              isStatement && party === null
                ? definition.icon
                : view.prompt === "No active book yet"
                  ? "book"
                  : "calendar"
            }
            message={view.prompt}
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
            <ReportTableView table={view.table} label={definition.title} currency={base} />
            {view.more ? (
              <div className="reports-no-print flex flex-wrap items-center gap-3">
                <Button onClick={view.more.load} pending={view.more.loading}>
                  Load more
                </Button>
                <p className="text-sm text-text-2">Export includes loaded rows only.</p>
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
