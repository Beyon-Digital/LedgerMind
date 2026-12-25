//! One GST return, to look at only: where it stands, what is left to do, the
//! problems found in it, and what it comes to.

import React from "react";
import { useLocalSearchParams } from "expo-router";
import { useQuery } from "@tanstack/react-query";
import {
  formatAmount,
  gstNotReadyWords,
  gstReturnsApi,
  isGstReturnPrepared,
  type GstPreparedReturn,
  type GstReturnForm,
} from "@finops/api-client";
import {
  CardShell,
  DataCard,
  ErrorState,
  Kv,
  NText,
  Notice,
  RowSkeleton,
  useTheme,
} from "@finops/ui-native";

import { ScreenShell } from "../../components/shell";
import {
  FORM_NAMES,
  fullDate,
  headWords,
  periodName,
} from "../../lib/gst-filing";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";

/** The most problems worth reading on a phone. */
const SHOWN = 50;

export function GstReturnDetailScreen(): React.JSX.Element {
  const tenant = useActiveTenant();
  const params = useLocalSearchParams<{
    registration_id: string;
    form: string;
    period_start: string;
    period_months: string;
  }>();
  const form: GstReturnForm = params.form === "GSTR3B" ? "GSTR3B" : "GSTR1";
  const about = {
    registration_id: params.registration_id ?? "",
    form,
    period_start: params.period_start ?? "",
    period_months: params.period_months === "3" ? (3 as const) : (1 as const),
  };
  const found = useQuery({
    queryKey: [...workspaceKeys.tax(tenant), "returns", "one", about],
    staleTime: stale.feed,
    enabled: about.registration_id !== "" && about.period_start !== "",
    queryFn: ({ signal }) =>
      gstReturnsApi.detail({ ...about, limit: SHOWN }, { signal }),
  });
  const detail = found.data;
  return (
    <ScreenShell route="/tax/return" title={FORM_NAMES[form]}>
      {found.isLoading ? (
        <>
          <RowSkeleton />
          <RowSkeleton />
        </>
      ) : !detail ? (
        <ErrorState
          title="Couldn’t load this return"
          body={found.error ? queryError(found.error) : undefined}
          onRetry={found.error ? () => void found.refetch() : undefined}
        />
      ) : isGstReturnPrepared(detail) ? (
        <Prepared detail={detail} />
      ) : (
        <CardShell
          icon="tax"
          title={periodName(detail)}
          subtitle={detail.gstin}
        >
          <Kv label="State" value="Not prepared yet" />
        </CardShell>
      )}
    </ScreenShell>
  );
}

function Prepared({
  detail,
}: {
  detail: GstPreparedReturn;
}): React.JSX.Element {
  const { colors } = useTheme();
  const { filing, conditions, exceptions, exception_counts: counts } = detail;
  const paid = detail.settlement ?? null;
  const left = filing ? [] : gstNotReadyWords(detail.not_ready);
  const more = counts.blocking + counts.warnings - exceptions.length;
  const inr = (amount: string) => formatAmount(amount, "INR");
  return (
    <>
      <CardShell icon="tax" title={periodName(detail)} subtitle={detail.gstin}>
        <Kv
          label="State"
          value={
            paid
              ? "Filed and paid"
              : filing
                ? "Filed"
                : detail.ready_to_export
                  ? "Ready to file"
                  : "Prepared"
          }
        />
        {conditions.due_on ? (
          <Kv label="Due" value={fullDate(conditions.due_on)} />
        ) : null}
        {filing ? (
          <>
            <Kv label="Filed" value={fullDate(filing.filed_on)} />
            <Kv label="ARN" value={filing.arn} />
          </>
        ) : null}
        {paid ? <Kv label="Paid" value={fullDate(paid.payment_date)} /> : null}
        {detail.nil ? <Kv label="Return" value="Nil" /> : null}
      </CardShell>
      {filing && conditions.stale ? (
        <Notice tone="warning">The books changed after this was filed.</Notice>
      ) : null}
      {left.length > 0 ? (
        <DataCard icon="clock" title="Left to do">
          {left.map((words) => (
            <NText
              key={words}
              variant="body"
              color={colors.textPrimary}
              style={{ paddingVertical: 6 }}
            >
              {words}
            </NText>
          ))}
        </DataCard>
      ) : null}
      {exceptions.length > 0 ? (
        <DataCard icon="warning" title="Found in it">
          {exceptions.map((problem, index) => (
            <Problem
              key={`${problem.code}-${problem.header_id ?? ""}-${index}`}
              title={problem.reference}
              message={problem.message}
              blocking={problem.severity === "BLOCKING"}
            />
          ))}
          {more > 0 ? (
            <NText variant="small" color={colors.textSecondary}>
              {`${more} more on the web`}
            </NText>
          ) : null}
        </DataCard>
      ) : null}
      {detail.liability ? (
        <CardShell icon="accounting" title="Tax">
          <Kv
            stacked
            label="On sales"
            value={headWords(detail.liability.output_tax)}
          />
          <Kv
            stacked
            label="Reverse charge"
            value={headWords(detail.liability.reverse_charge)}
          />
          <Kv
            stacked
            label="Credit this period"
            value={headWords(detail.liability.net_credit)}
          />
          <Kv
            stacked
            label="To pay in cash"
            value={headWords(detail.liability.cash)}
          />
          <Kv
            stacked
            label="Credit carried forward"
            value={headWords(detail.liability.closing_credit)}
          />
        </CardShell>
      ) : detail.sections.length > 0 ? (
        <CardShell icon="accounting" title="Sales">
          {detail.sections.map((section) => (
            <Kv
              key={section.code}
              stacked
              label={`${section.label} · ${inr(section.taxable)}`}
              value={headWords(section.tax)}
            />
          ))}
        </CardShell>
      ) : null}
    </>
  );
}

/** One thing wrong with it. Its words wrap: they say what to put right. */
function Problem({
  title,
  message,
  blocking,
}: {
  title?: string;
  message: string;
  blocking: boolean;
}): React.JSX.Element {
  const { colors } = useTheme();
  return (
    <Kv
      stacked
      label={[blocking ? "To fix" : "To check", title]
        .filter(Boolean)
        .join(" · ")}
      value={
        <NText variant="body" color={colors.textPrimary}>
          {message}
        </NText>
      }
    />
  );
}
