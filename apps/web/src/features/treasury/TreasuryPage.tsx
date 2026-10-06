//! `screen.treasury` (expert-workbench) — "Cash ahead": the cash position
//! (confirmed/scheduled/expected totals), per-account balances, forecast
//! runs with their weekly lines, transfer suggestions, and scenario
//! evaluations. All money stays Monetary_String — totals render as the
//! server sent them (the "expected_cash_is_not_available_funds" disclosure
//! rides along verbatim).

import { useState } from "react";
import { useQuery } from "@tanstack/react-query";

import { Badge, CardShell, KPIGrid, MetricCard, Select, Text } from "@finops/ui";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import {
  BookScopeSelect,
  ScopeTabs,
  TableCard,
  Workbench,
  displayMoney,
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
  type CashPositionAccountRow,
  type ForecastLineRow,
  type ForecastRunRow,
  type TreasuryAccountRow,
  type TreasurySuggestionRow,
} from "../../lib/workbench";
import type { JsonRecord } from "@finops/api-client";

type TreasuryTab = "position" | "forecast" | "suggestions" | "scenarios" | "accounts";

export function TreasuryPage(): React.JSX.Element {
  const tenant = useActiveTenant();
  const scope = useBookScope();
  const [tab, setTab] = useState<TreasuryTab>("position");
  const [runId, setRunId] = useState<string | null>(null);
  const [suggestionStatus, setSuggestionStatus] = useState("");

  const positions = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "cash-positions", scope.bookId],
    staleTime: stale.overview,
    enabled: scope.bookId != null,
    queryFn: ({ signal }) => getCashPositions({ book_id: scope.bookId ?? undefined }, { signal }),
  });
  const runs = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "forecast-runs"],
    staleTime: stale.overview,
    enabled: tab === "forecast",
    queryFn: ({ signal }) => listForecastRuns(20, { signal }),
  });
  const forecast = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "forecast", runId],
    staleTime: stale.overview,
    enabled: tab === "forecast" && runId != null,
    queryFn: ({ signal }) => getForecast(runId as string, { signal }),
  });
  const suggestions = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "treasury-suggestions", suggestionStatus],
    staleTime: stale.overview,
    enabled: tab === "suggestions",
    queryFn: ({ signal }) =>
      listTreasurySuggestions({ status: suggestionStatus || undefined }, { signal }),
  });
  const evaluations = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "treasury-evaluations"],
    staleTime: stale.overview,
    enabled: tab === "scenarios",
    queryFn: ({ signal }) => listScenarioEvaluations(20, { signal }),
  });
  const accounts = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "treasury-accounts", scope.bookId],
    staleTime: stale.accounts,
    enabled: tab === "accounts" && scope.bookId != null,
    queryFn: ({ signal }) => listCashAccounts(scope.bookId, { signal }),
  });

  const pos = positions.data;
  const evalList: JsonRecord[] = evaluations.data ?? [];

  return (
    <Workbench
      title="Cash ahead"
      subtitle="Position today and the forecast horizon — expected cash is not spendable."
      scope={
        <>
          <BookScopeSelect scope={scope} />
          <ScopeTabs<TreasuryTab>
            value={tab}
            onChange={setTab}
            options={[
              { value: "position", label: "Position" },
              { value: "forecast", label: "Forecast" },
              { value: "suggestions", label: "Suggestions" },
              { value: "scenarios", label: "Scenarios" },
              { value: "accounts", label: "Accounts" },
            ]}
          />
        </>
      }
    >
      {pos ? (
        <KPIGrid>
          <MetricCard
            label="Available"
            value={displayMoney(pos.totals.confirmed.available)}
            footer={`Confirmed at ${fmtDate(pos.as_of)}`}
          />
          <MetricCard
            label="Booked"
            value={displayMoney(pos.totals.confirmed.booked)}
            footer={pos.functional_currency}
          />
          <MetricCard
            label="Expected in"
            value={displayMoney(pos.totals.expected.inflows)}
            footer="Not spendable yet"
          />
          <MetricCard
            label="Expected out"
            value={displayMoney(pos.totals.expected.outflows)}
            footer="Scheduled + expected"
          />
        </KPIGrid>
      ) : null}
      {pos && pos.disclosures.length > 0 ? (
        <CardShell title="Disclosures">
          <div style={{ padding: "4px 16px 12px", display: "grid", gap: 4 }}>
            {pos.disclosures.map((d) => (
              <Text key={d} variant="small" color="secondary">
                {titleCase(d)}
              </Text>
            ))}
          </div>
        </CardShell>
      ) : null}

      {tab === "position" ? (
        <TableCard<CashPositionAccountRow>
          title="Accounts"
          subtitle={`Book balances as of ${pos ? fmtDate(pos.as_of) : "—"}`}
          columns={[
            {
              label: "Account",
              width: "120px",
              render: (a) => a.cash_key || shortId(a.account_id),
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
              render: (a) => displayMoney(a.book_balance),
            },
            {
              label: "Functional",
              width: "130px",
              align: "right",
              render: (a) => displayMoney(a.book_balance_functional),
            },
            {
              label: "Restricted",
              width: "110px",
              align: "right",
              render: (a) => displayMoney(a.restricted),
            },
            {
              label: "Available",
              width: "130px",
              align: "right",
              render: (a) => displayMoney(a.available),
            },
          ]}
          rows={pos?.accounts ?? []}
          getKey={(a) => a.cash_account_id}
          loading={scope.loading || positions.isLoading}
          error={
            scope.error || positions.error ? (scope.error ?? queryError(positions.error)) : null
          }
          onRetry={() => void positions.refetch()}
          emptyTitle="No cash accounts"
          emptyBody="No cash accounts are registered for this book."
        />
      ) : null}

      {tab === "forecast" ? (
        <>
          <TableCard<ForecastRunRow>
            title="Forecast runs"
            subtitle="Recorded cash forecasts — pick one for the weekly projection."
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
              { label: "Run", width: "90px", render: (r) => shortId(r.forecast_run_id) },
            ]}
            rows={runs.data ?? []}
            getKey={(r) => r.forecast_run_id}
            onRowClick={(r) => setRunId(r.forecast_run_id)}
            loading={runs.isLoading}
            error={runs.error ? queryError(runs.error) : null}
            onRetry={() => void runs.refetch()}
            emptyTitle="No forecast runs"
            emptyBody="No cash forecasts have been generated yet."
          />
          {runId ? (
            <TableCard<ForecastLineRow>
              title={`Forecast ${shortId(runId)}`}
              subtitle="Weekly projection — expected amounts only."
              columns={[
                {
                  label: "Week",
                  width: "70px",
                  align: "right",
                  render: (l) => String(l.week_index),
                },
                { label: "Start", width: "110px", render: (l) => fmtDate(l.week_start) },
                { label: "End", width: "110px", render: (l) => fmtDate(l.week_end) },
                { label: "Measure", width: "1.4fr", render: (l) => titleCase(l.measure) },
                {
                  label: "Amount",
                  width: "140px",
                  align: "right",
                  render: (l) => displayMoney(l.amount),
                },
                {
                  label: "Sources",
                  width: "70px",
                  align: "right",
                  render: (l) => String(l.source_count),
                },
              ]}
              rows={forecast.data?.lines ?? []}
              getKey={(l, i) => `${l.week_index}-${l.measure}-${i}`}
              loading={forecast.isLoading}
              error={forecast.error ? queryError(forecast.error) : null}
              onRetry={() => void forecast.refetch()}
              emptyTitle="No forecast lines"
              emptyBody="This run produced no weekly projection lines."
            />
          ) : null}
        </>
      ) : null}

      {tab === "suggestions" ? (
        <TableCard<TreasurySuggestionRow>
          title="Transfer suggestions"
          subtitle="Server-proposed funding moves — review, never auto-executed."
          columns={[
            { label: "Kind", width: "130px", render: (s) => titleCase(s.kind) },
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
              render: (s) => displayMoney(s.amount),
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
          emptyBody="The treasury engine has no pending proposals."
        />
      ) : null}

      {tab === "scenarios" ? (
        <TableCard<JsonRecord>
          title="Scenario evaluations"
          subtitle="Recorded what-if runs against the cash forecast."
          columns={[
            { label: "Scenario", width: "140px", render: (e) => shortId(e.scenario_id as string) },
            {
              label: "Run",
              width: "140px",
              render: (e) => shortId((e.evaluation_id as string) ?? (e.run_id as string)),
            },
            { label: "Evaluated", width: "150px", render: (e) => pick(e.evaluated_at as string) },
            { label: "Detail", width: "2fr", render: (e) => JSON.stringify(e).slice(0, 140) },
          ]}
          rows={evalList}
          getKey={(_, i) => i}
          loading={evaluations.isLoading}
          error={evaluations.error ? queryError(evaluations.error) : null}
          onRetry={() => void evaluations.refetch()}
          emptyTitle="No evaluations"
          emptyBody="No scenario evaluations have been recorded."
        />
      ) : null}

      {tab === "accounts" ? (
        <TableCard<TreasuryAccountRow>
          title="Cash accounts"
          subtitle="Registered cash/bank accounts feeding the position."
          columns={[
            { label: "Key", width: "140px", render: (a) => a.cash_key },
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
              render: (a) => displayMoney(a.restricted_amount),
            },
            { label: "Reason", width: "1.4fr", render: (a) => pick(a.restricted_reason) },
            { label: "Account", width: "90px", render: (a) => shortId(a.account_id) },
          ]}
          rows={accounts.data ?? []}
          getKey={(a) => a.cash_account_id}
          loading={accounts.isLoading}
          error={accounts.error ? queryError(accounts.error) : null}
          onRetry={() => void accounts.refetch()}
          emptyTitle="No cash accounts"
          emptyBody="No cash accounts are registered."
        />
      ) : null}
    </Workbench>
  );
}
