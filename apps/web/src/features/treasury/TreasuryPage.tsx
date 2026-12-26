//! `screen.treasury` (expert-workbench) — "Cash flow forecast": the newest
//! forecast's weekly lines first, then tabs for the cash position
//! (confirmed/scheduled/expected totals and per-account balances), past
//! forecast runs, transfer suggestions, scenario evaluations and cash
//! accounts. All money stays Monetary_String — totals render as the
//! server sent them (the "expected_cash_is_not_available_funds" disclosure
//! rides along verbatim).

import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";

import type { IconName } from "@finops/icons";
import { Badge, KPIGrid, MoneyText, Select, Surface, Text } from "@finops/ui";
import { Landmark, TrendingUp } from "@finops/ui/icons";
import {
  Button,
  IconChip,
  InlineError,
  Tabs,
  TabsContent,
  TabsList,
  TabsTrigger,
} from "@finops/ui/primitives";
import { HeaderAction } from "../../app/HeaderAction";
import { useAttempt } from "../../lib/attempt";
import { formatDate } from "../../lib/dates";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import {
  BookScopeSelect,
  TableCard,
  Workbench,
  fmtDate,
  pick,
  shortId,
  statusTone,
  titleCase,
  useBookScope,
} from "../workbench/Workbench";
import {
  getCashPositions,
  getForecast,
  listCashAccounts,
  listForecastRuns,
  listScenarioEvaluations,
  listTreasurySuggestions,
  runForecast,
  type CashPositionAccountRow,
  type ForecastRunRow,
  type TreasuryAccountRow,
  type TreasurySuggestionRow,
} from "../../lib/workbench";
import type { JsonRecord } from "@finops/api-client";
import {
  forecastWeeks,
  formatAmount,
  uncountedAccounts,
  type ForecastWeek,
} from "@finops/api-client";
import { inWords } from "../common/list";
import { todayIsoDate } from "../money-in/model";
import { listBankAccounts, suiteKeys } from "../suite/api";
import { CashAccountDialog, CountAccountsDialog } from "./CashAccountDialogs";

type TreasuryTab = "position" | "runs" | "suggestions" | "scenarios" | "accounts";

const VIEWS: ReadonlyArray<{ value: TreasuryTab; label: string }> = [
  { value: "position", label: "Position" },
  { value: "runs", label: "Past forecasts" },
  { value: "suggestions", label: "Suggestions" },
  { value: "scenarios", label: "Scenarios" },
  { value: "accounts", label: "Accounts" },
];

const ROLE_ICON: Record<string, IconName> = {
  OPERATING_CASH: "bank",
  RESTRICTED_CASH: "shield",
  CLEARING: "refresh",
};

const SUGGESTION_ICON: Record<string, IconName> = {
  SCHEDULE_PAYMENT: "calendar",
  FUND_DEFICIT_PREP: "bank",
  ACCELERATE_RECEIPT: "money-in",
};

const DAY = { month: "short", day: "numeric" } as const;
/** The first is today, with all that is overdue. */
const weekName = (week: ForecastWeek): string =>
  week.week_index === 0
    ? "Now"
    : `${formatDate(week.week_start, DAY) ?? ""} – ${formatDate(week.week_end, DAY) ?? ""}`;

function withIcon(icon: IconName, text: string): React.JSX.Element {
  return (
    <span className="flex items-center gap-2">
      <IconChip icon={icon} size="sm" />
      {text}
    </span>
  );
}

/** One total of the cash position. The amount is shown exactly as the other
 * summary cards show it. */
function CashFigure({
  icon,
  label,
  value,
  footer,
}: {
  icon: IconName;
  label: string;
  value: string;
  footer?: string;
}): React.JSX.Element {
  return (
    <Surface
      tone="primary"
      radius="xl"
      bordered
      elevation="md"
      // Same box as the shared metric card; the legacy reset outranks utilities.
      style={{ padding: "16px 18px", minWidth: 0 }}
    >
      <div className="flex items-center gap-3">
        <IconChip icon={icon} size="sm" />
        <Text variant="small" color="secondary" truncate>
          {label}
        </Text>
      </div>
      <div className="mt-3">
        <MoneyText amount={value} variant="title" />
      </div>
      {footer ? (
        <Text variant="small" color="secondary" truncate>
          {footer}
        </Text>
      ) : null}
    </Surface>
  );
}

export function TreasuryPage(): React.JSX.Element {
  const tenant = useActiveTenant();
  const scope = useBookScope();
  const [tab, setTab] = useState<TreasuryTab>("position");
  const [runId, setRunId] = useState<string | null>(null);
  const [suggestionStatus, setSuggestionStatus] = useState("");
  const [counting, setCounting] = useState(false);
  const [changing, setChanging] = useState<TreasuryAccountRow | null>(null);

  const positions = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "cash-positions", scope.bookId],
    staleTime: stale.overview,
    enabled: scope.bookId != null,
    queryFn: ({ signal }) => getCashPositions({ book_id: scope.bookId ?? undefined }, { signal }),
  });
  const runs = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "forecast-runs", scope.bookId],
    staleTime: stale.overview,
    enabled: scope.bookId != null,
    queryFn: ({ signal }) => listForecastRuns(scope.bookId, 20, { signal }),
  });
  // The list is newest first, so the newest forecast shows until one is picked.
  const shownRunId = runId ?? runs.data?.[0]?.forecast_run_id ?? null;
  const shownRun = runs.data?.find((r) => r.forecast_run_id === shownRunId);
  const forecast = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "forecast", shownRunId],
    staleTime: stale.overview,
    enabled: shownRunId != null,
    queryFn: ({ signal }) => getForecast(shownRunId as string, { signal }),
  });
  const suggestions = useQuery({
    queryKey: [
      ...workspaceKeys.tenant(tenant),
      "treasury-suggestions",
      scope.bookId,
      suggestionStatus,
    ],
    staleTime: stale.overview,
    enabled: tab === "suggestions" && scope.bookId != null,
    queryFn: ({ signal }) =>
      listTreasurySuggestions(scope.bookId, { status: suggestionStatus || undefined }, { signal }),
  });
  const evaluations = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "treasury-evaluations", scope.bookId],
    staleTime: stale.overview,
    enabled: tab === "scenarios" && scope.bookId != null,
    queryFn: ({ signal }) => listScenarioEvaluations(scope.bookId, 20, { signal }),
  });
  const accounts = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "treasury-accounts", scope.bookId],
    staleTime: stale.accounts,
    enabled: scope.bookId != null,
    queryFn: ({ signal }) => listCashAccounts(scope.bookId, { signal }),
  });

  const banks = useQuery({
    queryKey: suiteKeys.bankAccounts(),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listBankAccounts({ signal }),
  });
  // Known only once both lists are: a half answer would offer what is counted.
  const uncounted = accounts.data && banks.data ? uncountedAccounts(accounts.data, banks.data) : [];
  const client = useQueryClient();
  const refresh = (...lists: string[]) =>
    Promise.all(
      lists.map((list) =>
        client.invalidateQueries({
          queryKey: [...workspaceKeys.tenant(tenant), list, scope.bookId],
        }),
      ),
    );
  const countedAgain = () => void refresh("cash-positions", "treasury-accounts");
  const attempt = useAttempt("treasury.forecast.run");
  const run = useMutation({
    mutationFn: () => {
      const asOf = todayIsoDate();
      const bookId = scope.bookId as string;
      return attempt.run([bookId, asOf], (key) => runForecast(bookId, asOf, key));
    },
    meta: { success: "Forecast ready" },
    onSuccess: async () => {
      setRunId(null);
      await refresh("forecast-runs");
    },
  });
  const countAction = uncounted.length ? (
    <Button onClick={() => setCounting(true)}>Count bank accounts</Button>
  ) : undefined;

  const pos = positions.data;
  const evalList: JsonRecord[] = evaluations.data ?? [];

  return (
    <Workbench
      title="Cash flow forecast"
      scope={<BookScopeSelect scope={scope} />}
      actions={
        <>
          {uncounted.length ? (
            <HeaderAction
              icon={Landmark}
              label="Count bank accounts"
              onClick={() => setCounting(true)}
            />
          ) : null}
          <HeaderAction
            icon={TrendingUp}
            label="Run forecast"
            primary
            disabled={scope.bookId == null || run.isPending}
            onClick={() => run.mutate()}
          />
        </>
      }
    >
      {counting && scope.bookId ? (
        <CountAccountsDialog
          bookId={scope.bookId}
          accounts={uncounted}
          onClose={() => setCounting(false)}
          onDone={countedAgain}
        />
      ) : null}
      {changing && scope.bookId ? (
        <CashAccountDialog
          bookId={scope.bookId}
          account={changing}
          onClose={() => setChanging(null)}
          onDone={countedAgain}
        />
      ) : null}
      {run.isError ? <InlineError message={inWords(run.error)} /> : null}
      <TableCard<ForecastWeek>
        icon="trend"
        title="Forecast"
        subtitle={
          shownRun
            ? [
                `As of ${fmtDate(shownRun.as_of)}`,
                `${shownRun.horizon_weeks} weeks`,
                shownRun.functional_currency,
                shownRun.stale_sources ? "Stale" : "Fresh",
              ].join(" · ")
            : undefined
        }
        columns={[
          { label: "Week", width: "1.4fr", render: weekName },
          {
            label: "Money in",
            width: "1fr",
            align: "right",
            render: (w) => formatAmount(w.money_in, shownRun?.functional_currency),
          },
          {
            label: "Money out",
            width: "1fr",
            align: "right",
            render: (w) => formatAmount(w.money_out, shownRun?.functional_currency),
          },
          {
            label: "Closing",
            width: "1fr",
            align: "right",
            render: (w) => formatAmount(w.close, shownRun?.functional_currency),
          },
          {
            label: "Confirmed only",
            width: "1fr",
            align: "right",
            render: (w) => formatAmount(w.confirmed_close, shownRun?.functional_currency),
          },
        ]}
        rows={forecastWeeks(forecast.data?.lines ?? [])}
        getKey={(w) => w.week_index}
        loading={runs.isLoading || forecast.isLoading}
        error={runs.error || forecast.error ? queryError(runs.error ?? forecast.error) : null}
        onRetry={() => void (runs.error ? runs.refetch() : forecast.refetch())}
        emptyTitle={shownRunId ? "No forecast lines" : "No forecast runs"}
      />

      <Tabs value={tab} onValueChange={(next) => setTab(next as TreasuryTab)}>
        <TabsList aria-label="Cash view">
          {VIEWS.map((view) => (
            <TabsTrigger key={view.value} value={view.value}>
              {view.label}
            </TabsTrigger>
          ))}
        </TabsList>
        <TabsContent value={tab}>
          {tab === "position" ? (
            <>
              {pos ? (
                <KPIGrid>
                  <CashFigure
                    icon="money"
                    label="Available"
                    value={formatAmount(pos.totals.confirmed.available, pos.functional_currency)}
                    footer={`Confirmed at ${fmtDate(pos.as_of)}`}
                  />
                  <CashFigure
                    icon="book"
                    label="Booked"
                    value={formatAmount(pos.totals.confirmed.booked, pos.functional_currency)}
                    footer={pos.functional_currency}
                  />
                  <CashFigure
                    icon="money-in"
                    label="Expected in"
                    value={formatAmount(pos.totals.expected.inflows, pos.functional_currency)}
                  />
                  <CashFigure
                    icon="money-out"
                    label="Expected out"
                    value={formatAmount(pos.totals.expected.outflows, pos.functional_currency)}
                  />
                </KPIGrid>
              ) : null}
              {pos && pos.disclosures.length > 0 ? (
                <ul aria-label="Disclosures" className="m-0 flex list-none flex-col gap-1 p-0">
                  {pos.disclosures.map((d) => (
                    <li key={d} className="text-sm text-text-2">
                      {titleCase(d)}
                    </li>
                  ))}
                </ul>
              ) : null}
              <TableCard<CashPositionAccountRow>
                icon="bank"
                title="Balances"
                columns={[
                  {
                    label: "Account",
                    width: "170px",
                    render: (a) =>
                      withIcon(ROLE_ICON[a.role] ?? "bank", a.cash_key || shortId(a.account_id)),
                  },
                  { label: "Role", width: "120px", render: (a) => titleCase(a.role) },
                  { label: "Currency", width: "80px", render: (a) => a.currency },
                  {
                    label: "Status",
                    width: "90px",
                    render: (a) => <Badge tone={statusTone(a.status)}>{titleCase(a.status)}</Badge>,
                  },
                  {
                    label: "Book balance",
                    width: "130px",
                    align: "right",
                    render: (a) => formatAmount(a.book_balance, a.currency),
                  },
                  {
                    label: "Functional",
                    width: "130px",
                    align: "right",
                    render: (a) =>
                      formatAmount(a.book_balance_functional, pos?.functional_currency),
                  },
                  {
                    label: "Restricted",
                    width: "110px",
                    align: "right",
                    render: (a) => formatAmount(a.restricted, a.currency),
                  },
                  {
                    label: "Available",
                    width: "130px",
                    align: "right",
                    render: (a) => formatAmount(a.available, a.currency),
                  },
                ]}
                rows={pos?.accounts ?? []}
                getKey={(a) => a.cash_account_id}
                loading={scope.loading || positions.isLoading}
                error={
                  scope.error || positions.error
                    ? (scope.error ?? queryError(positions.error))
                    : null
                }
                onRetry={() => void positions.refetch()}
                emptyTitle="No accounts counted as cash"
                emptyAction={countAction}
              />
            </>
          ) : null}

          {tab === "runs" ? (
            <TableCard<ForecastRunRow>
              icon="trend"
              title="Past forecasts"
              columns={[
                { label: "As of", width: "110px", render: (r) => fmtDate(r.as_of) },
                { label: "Kind", width: "110px", render: (r) => titleCase(r.kind) },
                {
                  label: "Horizon",
                  width: "80px",
                  align: "right",
                  render: (r) => `${r.horizon_weeks}w`,
                },
                { label: "Currency", width: "80px", render: (r) => r.functional_currency },
                {
                  label: "Stale",
                  width: "80px",
                  render: (r) =>
                    r.stale_sources ? <Badge tone="warning">Stale</Badge> : <Badge>Fresh</Badge>,
                },
                {
                  label: "Shown",
                  width: "80px",
                  render: (r) => (r.forecast_run_id === shownRunId ? "Shown" : "—"),
                },
              ]}
              rows={runs.data ?? []}
              getKey={(r) => r.forecast_run_id}
              onRowClick={(r) => setRunId(r.forecast_run_id)}
              loading={runs.isLoading}
              error={runs.error ? queryError(runs.error) : null}
              onRetry={() => void runs.refetch()}
              emptyTitle="No forecast runs"
            />
          ) : null}

          {tab === "suggestions" ? (
            <TableCard<TreasurySuggestionRow>
              icon="arrow"
              title="Transfer suggestions"
              columns={[
                {
                  label: "Kind",
                  width: "200px",
                  render: (s) => withIcon(SUGGESTION_ICON[s.kind] ?? "payments", titleCase(s.kind)),
                },
                {
                  label: "Status",
                  width: "100px",
                  render: (s) => <Badge tone={statusTone(s.status)}>{titleCase(s.status)}</Badge>,
                },
                { label: "Value date", width: "110px", render: (s) => fmtDate(s.value_date) },
                { label: "Currency", width: "80px", render: (s) => s.currency },
                {
                  label: "Amount",
                  width: "130px",
                  align: "right",
                  render: (s) => formatAmount(s.amount, s.currency),
                },
                { label: "Beneficiary", width: "110px", render: (s) => shortId(s.beneficiary_id) },
                { label: "Note", width: "1.4fr", render: (s) => pick(s.note) },
              ]}
              rows={suggestions.data ?? []}
              getKey={(s) => s.suggestion_id}
              loading={suggestions.isLoading}
              error={suggestions.error ? queryError(suggestions.error) : null}
              onRetry={() => void suggestions.refetch()}
              filter={{
                extra: (
                  <Select
                    size="md"
                    value={suggestionStatus}
                    onChange={(e) => setSuggestionStatus(e.currentTarget.value)}
                    aria-label="Suggestion status"
                  >
                    <option value="">All statuses</option>
                    <option value="PENDING">Pending</option>
                    <option value="ACCEPTED">Accepted</option>
                    <option value="DENIED">Denied</option>
                    <option value="EXPIRED">Expired</option>
                  </Select>
                ),
              }}
              emptyTitle="No suggestions"
            />
          ) : null}

          {tab === "scenarios" ? (
            <TableCard<JsonRecord>
              icon="chart"
              title="Scenario evaluations"
              columns={[
                {
                  label: "Scenario",
                  width: "140px",
                  render: (e) => shortId(e.scenario_id as string),
                },
                {
                  label: "Run",
                  width: "140px",
                  render: (e) => shortId((e.evaluation_id as string) ?? (e.run_id as string)),
                },
                {
                  label: "Evaluated",
                  width: "150px",
                  render: (e) => pick(e.evaluated_at as string),
                },
                { label: "Detail", width: "2fr", render: (e) => JSON.stringify(e).slice(0, 140) },
              ]}
              rows={evalList}
              getKey={(_, i) => i}
              loading={evaluations.isLoading}
              error={evaluations.error ? queryError(evaluations.error) : null}
              onRetry={() => void evaluations.refetch()}
              emptyTitle="No evaluations"
            />
          ) : null}

          {tab === "accounts" ? (
            <TableCard<TreasuryAccountRow>
              icon="wallet"
              title="Cash accounts"
              columns={[
                {
                  label: "Account",
                  width: "180px",
                  render: (a) => withIcon(ROLE_ICON[a.role] ?? "bank", a.cash_key),
                },
                { label: "Role", width: "120px", render: (a) => titleCase(a.role) },
                { label: "Currency", width: "80px", render: (a) => a.currency },
                {
                  label: "Status",
                  width: "100px",
                  render: (a) => <Badge tone={statusTone(a.status)}>{titleCase(a.status)}</Badge>,
                },
                {
                  label: "Restricted",
                  width: "120px",
                  align: "right",
                  render: (a) => formatAmount(a.restricted_amount, a.currency),
                },
                { label: "Reason", width: "1.4fr", render: (a) => pick(a.restricted_reason) },
              ]}
              rows={accounts.data ?? []}
              getKey={(a) => a.cash_account_id}
              loading={accounts.isLoading}
              error={accounts.error ? queryError(accounts.error) : null}
              onRetry={() => void accounts.refetch()}
              onRowClick={setChanging}
              emptyTitle="No accounts counted as cash"
              emptyAction={countAction}
            />
          ) : null}
        </TabsContent>
      </Tabs>
    </Workbench>
  );
}
