//! The GST calendar, to look at only: what is due and when, what was filed, and
//! the bills whose credit waits for the supplier to report them.

import React from "react";
import { View } from "react-native";
import { useRouter } from "expo-router";
import { useQuery } from "@tanstack/react-query";
import {
  gstReturnsApi,
  type GstCalendarRegistration,
  type GstCalendarReturn,
} from "@finops/api-client";
import {
  DataCard,
  EmptyState,
  ErrorState,
  ListRow,
  NText,
  RowSkeleton,
  useTheme,
} from "@finops/ui-native";

import { ScreenShell } from "../../components/shell";
import {
  FORM_NAMES,
  STATUS_WORDS,
  fullDate,
  headWords,
  inOrder,
  periodName,
  problemWords,
  waitingBills,
  whenWords,
} from "../../lib/gst-filing";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";

export function GstReturnsScreen(): React.JSX.Element {
  const tenant = useActiveTenant();
  const calendar = useQuery({
    queryKey: [...workspaceKeys.tax(tenant), "returns", "calendar"],
    staleTime: stale.feed,
    queryFn: ({ signal }) => gstReturnsApi.calendar({}, { signal }),
  });
  const registrations = calendar.data?.registrations ?? [];
  return (
    <ScreenShell route="/tax/returns" title="GST returns" measure="list">
      {calendar.isLoading ? (
        <>
          <RowSkeleton />
          <RowSkeleton />
          <RowSkeleton />
        </>
      ) : calendar.error ? (
        <ErrorState
          title="Couldn’t load the returns"
          body={queryError(calendar.error)}
          onRetry={() => void calendar.refetch()}
        />
      ) : registrations.length === 0 ? (
        <EmptyState icon="tax" title="No GST registration" />
      ) : (
        registrations.map((own) => (
          <Registration
            key={own.registration_id}
            own={own}
            named={registrations.length > 1}
            month={calendar.data!.today.slice(0, 7)}
          />
        ))
      )}
    </ScreenShell>
  );
}

function Registration({
  own,
  named,
  month,
}: {
  own: GstCalendarRegistration;
  /** There are several, so each says which it is. */
  named: boolean;
  month: string;
}): React.JSX.Element {
  const { open, filed } = inOrder(own.returns);
  const whose = named ? own.gstin : undefined;
  return (
    <>
      {open.length > 0 || filed.length === 0 ? (
        <DataCard
          icon="clock"
          title="To file"
          subtitle={whose}
          empty={{ title: "Nothing to file" }}
        >
          {open.map((item) => (
            <ReturnRow
              key={`${item.form}-${item.period}`}
              own={own}
              item={item}
            />
          ))}
        </DataCard>
      ) : null}
      <Waiting registrationId={own.registration_id} month={month} of={whose} />
      {filed.length > 0 ? (
        <DataCard icon="check" title="Filed" subtitle={whose}>
          {filed.map((item) => (
            <ReturnRow
              key={`${item.form}-${item.period}`}
              own={own}
              item={item}
            />
          ))}
        </DataCard>
      ) : null}
    </>
  );
}

function ReturnRow({
  own,
  item,
}: {
  own: GstCalendarRegistration;
  item: GstCalendarReturn;
}): React.JSX.Element {
  const router = useRouter();
  const problems =
    item.latest_version && !item.filing
      ? problemWords(item.latest_version)
      : null;
  return (
    <ListRow
      icon="tax"
      title={`${FORM_NAMES[item.form]} · ${periodName(item)}`}
      subtitle={[whenWords(item), problems].filter(Boolean).join(" · ")}
      status={
        item.reason === "composition_scheme"
          ? undefined
          : STATUS_WORDS[item.status]
      }
      onPress={() =>
        router.push({
          pathname: "/tax/return",
          params: {
            registration_id: own.registration_id,
            form: item.form,
            period_start: item.period_start,
            period_months: String(item.period_months),
          },
        } as never)
      }
    />
  );
}

function Waiting({
  registrationId,
  month,
  of,
}: {
  registrationId: string;
  month: string;
  of?: string;
}): React.JSX.Element | null {
  const { colors } = useTheme();
  const tenant = useActiveTenant();
  const bills = useQuery({
    queryKey: [
      ...workspaceKeys.tax(tenant),
      "returns",
      "waiting",
      registrationId,
      month,
    ],
    staleTime: stale.reports,
    queryFn: ({ signal }) => waitingBills(registrationId, month, { signal }),
  });
  if (bills.data?.total === 0) return null;
  const rows = bills.data?.rows ?? [];
  const more = (bills.data?.total ?? 0) - rows.length;
  return (
    <DataCard
      icon="vendors"
      title="Waiting for the supplier"
      subtitle={of}
      loading={bills.isLoading}
      error={bills.error ? { message: queryError(bills.error) } : null}
      onRetry={() => void bills.refetch()}
    >
      {rows.map((row, index) => (
        <View key={row.header_id ?? index} style={{ paddingVertical: 8 }}>
          <NText variant="strong" color={colors.textPrimary}>
            {row.supplier}
          </NText>
          <NText variant="small" color={colors.textSecondary}>
            {headWords(row.books)}
          </NText>
          <NText variant="small" color={colors.textTertiary}>
            {[
              row.reference?.number ?? row.book_number,
              row.claim_by ? `Claim by ${fullDate(row.claim_by)}` : null,
            ]
              .filter(Boolean)
              .join(" · ")}
          </NText>
        </View>
      ))}
      {more > 0 ? (
        <NText variant="small" color={colors.textSecondary}>
          {`${more} more on the web`}
        </NText>
      ) : null}
    </DataCard>
  );
}
