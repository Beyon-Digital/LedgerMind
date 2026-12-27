import React, { useState } from "react";
import { StyleSheet, View } from "react-native";
import { useQuery } from "@tanstack/react-query";
import {
  CardShell,
  DataCard,
  ListRow,
  MetricCard,
  NText,
  Segmented,
  useTheme,
} from "@finops/ui-native";

import { usePrimaryBook } from "../../lib/finance";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import {
  fmtDate,
  getCashPositions,
  getForecast,
  listCashAccounts,
  listForecastRuns,
  listTreasurySuggestions,
  pick,
  shortId,
  statusTone,
  titleCase,
} from "../../lib/workbench";
import { ScreenShell } from "../../components/shell";
import { forecastWeeks, formatAmount } from "@finops/api-client";

type Tab = "position" | "forecast" | "suggestions" | "accounts";

/** `screen.treasury` — "Cash ahead": book position today (expected vs
 * confirmed), forecast runs, payment suggestions, and cash accounts. */
export function TreasuryScreen(): React.JSX.Element {
  const { colors } = useTheme();
  const tenant = useActiveTenant();
  const [tab, setTab] = useState<Tab>("position");
  const [runId, setRunId] = useState<string | null>(null);
  const book = usePrimaryBook();
  const bookId = book.data ?? null;

  const positions = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "cash-positions", bookId],
    staleTime: stale.overview,
    enabled: bookId != null,
    queryFn: ({ signal }) =>
      getCashPositions({ book_id: bookId ?? undefined }, { signal }),
  });
  const runs = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "forecast-runs", bookId],
    staleTime: stale.overview,
    enabled: tab === "forecast" && bookId != null,
    queryFn: ({ signal }) => listForecastRuns(bookId, 20, { signal }),
  });
  const forecast = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "forecast", runId],
    staleTime: stale.overview,
    enabled: tab === "forecast" && runId != null,
    queryFn: ({ signal }) => getForecast(runId as string, { signal }),
  });
  const suggestions = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "treasury-suggestions", bookId],
    staleTime: stale.overview,
    enabled: tab === "suggestions" && bookId != null,
    queryFn: ({ signal }) => listTreasurySuggestions(bookId, {}, { signal }),
  });
  const accounts = useQuery({
    queryKey: workspaceKeys.cashAccounts(tenant, bookId),
    staleTime: stale.accounts,
    enabled: tab === "accounts" && bookId != null,
    queryFn: ({ signal }) => listCashAccounts(bookId, { signal }),
  });
  const pos = positions.data;

  return (
    <ScreenShell route="/treasury" title="Cash flow forecast">
      {pos ? (
        <View style={styles.metrics}>
          <MetricCard
            icon="wallet"
            label="Available"
            value={formatAmount(
              pos.totals.confirmed.available,
              pos.functional_currency,
            )}
            footer={`As of ${fmtDate(pos.as_of)}`}
            style={{ flex: 1 }}
          />
          <MetricCard
            icon="money-in"
            label="Expected in"
            value={formatAmount(
              pos.totals.expected.inflows,
              pos.functional_currency,
            )}
            footer="Not spendable"
            style={{ flex: 1 }}
          />
          <MetricCard
            icon="money-out"
            label="Expected out"
            value={formatAmount(
              pos.totals.expected.outflows,
              pos.functional_currency,
            )}
            footer="Scheduled"
            style={{ flex: 1 }}
          />
        </View>
      ) : null}
      {pos && pos.disclosures.length > 0 ? (
        <CardShell icon="info" title="Disclosures">
          {pos.disclosures.map((d) => (
            <NText
              key={d}
              variant="small"
              color={colors.textTertiary}
              style={{ marginTop: 2 }}
            >
              {titleCase(d)}
            </NText>
          ))}
        </CardShell>
      ) : null}
      <Segmented<Tab>
        value={tab}
        onChange={setTab}
        options={[
          { value: "position", label: "Position", icon: "wallet" },
          { value: "forecast", label: "Forecast", icon: "trend" },
          { value: "suggestions", label: "Suggestions", icon: "sparkles" },
          { value: "accounts", label: "Accounts", icon: "bank" },
        ]}
      />
      {tab === "position" ? (
        <DataCard
          icon="bank"
          title="Accounts"
          subtitle={`Book balances as of ${pos ? fmtDate(pos.as_of) : "—"}`}
          loading={positions.isLoading}
          error={
            positions.error ? { message: queryError(positions.error) } : null
          }
          onRetry={() => void positions.refetch()}
          empty={{
            title: bookId ? "No cash accounts" : "No primary book",
            body: bookId
              ? "No account contributes to this book's cash position."
              : "This entity has no primary book yet.",
          }}
        >
          {(pos?.accounts ?? []).map((a) => (
            <ListRow
              key={a.cash_account_id}
              icon="bank"
              title={a.cash_key || shortId(a.account_id)}
              subtitle={`${titleCase(a.role)} · ${a.currency}`}
              status={{
                label: titleCase(a.status),
                tone: statusTone(a.status),
              }}
              amount={formatAmount(a.book_balance, a.currency)}
            />
          ))}
        </DataCard>
      ) : null}
      {tab === "forecast" ? (
        <>
          <DataCard
            icon="trend"
            title="Forecast runs"
            loading={runs.isLoading}
            error={runs.error ? { message: queryError(runs.error) } : null}
            onRetry={() => void runs.refetch()}
            empty={{
              title: "No forecasts",
              body: "Run a forecast from Copilot to see the horizon here.",
            }}
          >
            {(runs.data ?? []).map((r) => (
              <ListRow
                key={r.forecast_run_id}
                icon={r.stale_sources ? "clock" : "trend"}
                title={`${titleCase(r.kind)} · ${r.horizon_weeks}w`}
                subtitle={`as of ${fmtDate(r.as_of)}`}
                status={
                  r.stale_sources
                    ? { label: "Stale", tone: "warning" }
                    : { label: "Current", tone: "success" }
                }
                onPress={() => setRunId(r.forecast_run_id)}
              />
            ))}
          </DataCard>
          {runId ? (
            <DataCard
              icon="calendar"
              title={`Forecast ${shortId(runId)}`}
              loading={forecast.isLoading}
              error={
                forecast.error ? { message: queryError(forecast.error) } : null
              }
              onRetry={() => void forecast.refetch()}
              empty={{
                title: "No lines",
                body: "This forecast run has no weekly lines.",
              }}
            >
              {forecastWeeks(forecast.data?.lines ?? []).map((w) => (
                <ListRow
                  key={w.week_index}
                  icon="calendar"
                  title={
                    w.week_index === 0
                      ? "Now"
                      : `${fmtDate(w.week_start)} – ${fmtDate(w.week_end)}`
                  }
                  subtitle={`In ${formatAmount(w.money_in, forecast.data?.functional_currency)} · Out ${formatAmount(w.money_out, forecast.data?.functional_currency)}`}
                  amount={formatAmount(
                    w.close,
                    forecast.data?.functional_currency,
                  )}
                />
              ))}
            </DataCard>
          ) : null}
        </>
      ) : null}
      {tab === "suggestions" ? (
        <DataCard
          icon="sparkles"
          title="Suggestions"
          loading={suggestions.isLoading}
          error={
            suggestions.error
              ? { message: queryError(suggestions.error) }
              : null
          }
          onRetry={() => void suggestions.refetch()}
          empty={{
            title: "No suggestions",
            body: "Treasury suggestions appear when the engine sees them.",
          }}
        >
          {(suggestions.data ?? []).map((s) => (
            <ListRow
              key={s.suggestion_id}
              icon="sparkles"
              title={titleCase(s.kind)}
              subtitle={`${fmtDate(s.value_date)} · ${shortId(s.beneficiary_id)}`}
              status={{
                label: titleCase(s.status),
                tone: statusTone(s.status),
              }}
              amount={formatAmount(s.amount, s.currency)}
            />
          ))}
        </DataCard>
      ) : null}
      {tab === "accounts" ? (
        <DataCard
          icon="bank"
          title="Cash accounts"
          loading={accounts.isLoading}
          error={
            accounts.error ? { message: queryError(accounts.error) } : null
          }
          onRetry={() => void accounts.refetch()}
          empty={{
            title: "No accounts",
            body: "Cash accounts register through the chart.",
          }}
        >
          {(accounts.data ?? []).map((a) => (
            <ListRow
              key={a.cash_account_id}
              icon="bank"
              title={a.cash_key || shortId(a.account_id)}
              subtitle={`${titleCase(a.role)} · ${a.currency} · ${pick(a.bank_account_id)}`}
              status={{
                label: titleCase(a.status),
                tone: statusTone(a.status),
              }}
            />
          ))}
        </DataCard>
      ) : null}
    </ScreenShell>
  );
}

const styles = StyleSheet.create({
  metrics: { flexDirection: "row", flexWrap: "wrap", gap: 8 },
});
