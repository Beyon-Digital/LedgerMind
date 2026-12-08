import React from "react";
import { useQuery } from "@tanstack/react-query";
import { useLocalSearchParams, useRouter } from "expo-router";
import { ApiError } from "@finops/api-client";

import {
  Badge,
  Button,
  CardShell,
  CompletionHero,
  ErrorState,
  ListRow,
  MoneyText,
  NText,
  useTheme,
} from "@finops/ui-native";

import { moneyOutReads } from "../../lib/money-out";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { ScreenShell } from "../../components/shell";

/** screen.bill-approved — "Bill approved, not paid". The payment CTA opens the
 * payments lane (`/payments`). */
export function BillApprovedScreen(): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const { id: raw } = useLocalSearchParams<{ id: string }>();
  const billId = decodeURIComponent(raw ?? "");
  const tenant = useActiveTenant();
  const detail = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "money-out", "bill", billId],
    queryFn: () => moneyOutReads.getBill(billId),
    staleTime: stale.feed,
  });
  const bill = detail.data?.bill ?? null;
  const schedule = useQuery({
    queryKey: [
      ...workspaceKeys.tenant(tenant),
      "money-out",
      "bill-schedule",
      bill?.header_id,
    ],
    enabled: !!bill,
    queryFn: () => moneyOutReads.getSchedule(bill!.header_id),
    staleTime: stale.feed,
  });

  if (detail.error) {
    return (
      <ScreenShell route="/money/bills" title="Bill approved">
        <ErrorState
          title="Couldn't load the bill"
          body={queryError(detail.error)}
          onRetry={() => void detail.refetch()}
        />
      </ScreenShell>
    );
  }
  if (!bill) {
    return (
      <ScreenShell route="/money/bills" title="Bill approved">
        <NText variant="body" color={colors.textSecondary}>
          {detail.isLoading ? "Loading…" : "Bill not found."}
        </NText>
      </ScreenShell>
    );
  }

  const rows = schedule.data ? [schedule.data] : [];

  return (
    <ScreenShell route="/money/bills" title="Bill approved">
      <CompletionHero
        title="Bill approved"
        detail="On the books. Approval is not payment."
        primaryAction={
          <Button
            icon="wallet"
            onPress={() => router.push("/payments" as never)}
            block
          >
            Go to payments
          </Button>
        }
      >
        <Badge tone="success">{bill.lifecycle}</Badge>
      </CompletionHero>
      <CardShell
        icon="receipt"
        title="Approved bill"
        subtitle={bill.document_number ?? undefined}
      >
        <ListRow title="Vendor reference" subtitle={bill.vendor_reference} />
        <ListRow
          title="Invoice date"
          subtitle={shortDate(bill.vendor_invoice_date)}
        />
        <ListRow title="Document" subtitle={bill.document_number ?? "—"} />
        <ListRow
          title="Declared total"
          trailingTop={
            <MoneyText
              amount={bill.declared_total}
              currency={bill.currency}
              variant="smallMedium"
            />
          }
        />
      </CardShell>
      <CardShell
        icon="calendar"
        title="Payment schedule"
        subtitle="Due dates and states from the posted schedule"
      >
        {schedule.isLoading ? (
          <NText variant="small" color={colors.textTertiary}>
            Loading schedule…
          </NText>
        ) : schedule.error &&
          !(
            schedule.error instanceof ApiError &&
            schedule.error.kind === "not_found"
          ) ? (
          <ErrorState
            title="Couldn't load the schedule"
            body={queryError(schedule.error)}
            onRetry={() => void schedule.refetch()}
          />
        ) : rows.length === 0 ? (
          <NText variant="small" color={colors.textTertiary}>
            No schedule yet — the payable materialises on the next projection
            pass.
          </NText>
        ) : (
          rows.map((row) => (
            <ListRow
              key={row.schedule_id}
              title={`Due ${shortDate(row.due_date)}`}
              subtitle={
                row.state +
                (row.early_discount_percent
                  ? ` · ${row.early_discount_percent} early discount before ${shortDate(row.early_discount_before ?? "")}`
                  : "")
              }
              trailingTop={
                <MoneyText
                  amount={row.amount}
                  currency={bill.currency}
                  variant="smallMedium"
                />
              }
            />
          ))
        )}
      </CardShell>
      <CardShell
        icon="arrow"
        title="What's next"
        subtitle="This lane stops at approval"
      >
        <NText variant="small" color={colors.textSecondary}>
          Paying a bill is a separate, guarded step — the payments lane handles
          bank runs, allocations, and releases.
        </NText>
        <NText variant="caption" color={colors.textTertiary}>
          The payments lane ships with the money-out payments phase — this route
          is its entry placeholder.
        </NText>
      </CardShell>
      {bill.evidence_id ? (
        <Button
          variant="ghost"
          icon="file"
          onPress={() =>
            router.push(`/money/evidence/${bill.evidence_id}` as never)
          }
          block
        >
          Documents
        </Button>
      ) : null}
    </ScreenShell>
  );
}
