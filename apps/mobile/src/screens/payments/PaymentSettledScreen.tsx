//! screen.payment-settled (native) — the settled payment's record: payment,
//! provider dispatch, and the allocations it covered.

import React from "react";
import { View } from "react-native";
import { useLocalSearchParams, useRouter } from "expo-router";
import { useQuery } from "@tanstack/react-query";
import {
  Badge,
  Button,
  CardShell,
  CompletionHero,
  EmptyState,
  Kv,
  ListRow,
  MoneyText,
  NText,
  RowSkeleton,
  useTheme,
  SectionTitle,
} from "@finops/ui-native";

import { stale, workspaceKeys } from "../../lib/query";
import { useActiveTenant } from "../../lib/ui-hooks";
import {
  getDispatchByIntent,
  getPaymentIntent,
  getPaymentRecord,
  listSettlementAllocations,
} from "../../lib/payments";
import { ScreenShell } from "../../components/shell";

export function PaymentSettledScreen(): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const { intent: intentId, payment: paymentId } = useLocalSearchParams<{
    intent?: string;
    payment?: string;
  }>();
  const tenant = useActiveTenant();

  const intentQ = useQuery({
    queryKey: workspaceKeys.paymentIntent(intentId ?? "none", tenant),
    queryFn: ({ signal }) => getPaymentIntent(intentId!, { signal }),
    enabled: !!intentId,
    staleTime: stale.feed,
  });
  const dispatchQ = useQuery({
    queryKey: workspaceKeys.paymentDispatch(intentId ?? "none", tenant),
    queryFn: ({ signal }) =>
      getDispatchByIntent(intentId!, intentQ.data?.entity_id, { signal }),
    enabled: !!intentId && !!intentQ.data,
    staleTime: stale.feed,
  });
  const resolvedPaymentId = paymentId ?? dispatchQ.data?.payment_id ?? null;
  const paymentQ = useQuery({
    queryKey: workspaceKeys.paymentRecord(resolvedPaymentId ?? "none", tenant),
    queryFn: ({ signal }) => getPaymentRecord(resolvedPaymentId!, { signal }),
    enabled: !!resolvedPaymentId,
    staleTime: stale.feed,
  });
  const allocationsQ = useQuery({
    queryKey: [
      ...workspaceKeys.paymentRecord(resolvedPaymentId ?? "none", tenant),
      "allocations",
    ],
    queryFn: ({ signal }) =>
      listSettlementAllocations(paymentQ.data!.settlement_id!, { signal }),
    enabled: !!paymentQ.data?.settlement_id,
    staleTime: stale.feed,
  });

  const payment = paymentQ.data;
  const allocations = allocationsQ.data?.items ?? [];

  if (!intentId && !paymentId) {
    return (
      <ScreenShell route="/payments" title="Settled payment">
        <CardShell>
          <EmptyState
            icon="payments"
            title="No payment selected"
            body="Settled payments open here from the queue or dispatch."
          />
        </CardShell>
      </ScreenShell>
    );
  }

  return (
    <ScreenShell route="/payments" title="Settled payment">
      {paymentQ.isLoading || intentQ.isLoading ? <RowSkeleton /> : null}
      {payment ? (
        <View style={{ gap: 14 }}>
          <CompletionHero
            title="Payment settled"
            detail="The provider settled it and the books are updated."
            primaryAction={
              <Button block onPress={() => router.push("/payments" as never)}>
                Back to payments
              </Button>
            }
          >
            {payment.amount ? (
              <MoneyText
                amount={payment.amount}
                currency={payment.currency ?? null}
                variant="money"
              />
            ) : null}
          </CompletionHero>
          <CardShell>
            <SectionTitle
              icon="payments"
              title="Payment record"
              aside={
                <Badge tone="success">{payment.status ?? "SETTLED"}</Badge>
              }
            />
            <View style={{ marginTop: 10 }}>
              {payment.amount ? (
                <Kv
                  label="Amount"
                  value={
                    <MoneyText
                      amount={payment.amount}
                      currency={payment.currency ?? null}
                      variant="strong"
                    />
                  }
                />
              ) : null}
              <Kv label="Payment" value={payment.payment_id} />
              {payment.settlement_id ? (
                <Kv label="Settlement" value={payment.settlement_id} />
              ) : null}
              {payment.provider_ref ? (
                <Kv label="Provider ref" value={payment.provider_ref} />
              ) : null}
              {payment.accounting_date ? (
                <Kv label="Accounting date" value={payment.accounting_date} />
              ) : null}
              {payment.journal_id ? (
                <Kv label="Journal" value={payment.journal_id} />
              ) : null}
              {payment.unapplied_amount != null ? (
                <Kv
                  label="Unapplied"
                  value={
                    <MoneyText
                      amount={payment.unapplied_amount}
                      currency={payment.currency ?? null}
                      variant="small"
                    />
                  }
                />
              ) : null}
            </View>
          </CardShell>

          <CardShell icon="money-out" title="Where the money went">
            {allocations.map((a) => (
              <ListRow
                key={a.allocation_id}
                icon="receipt"
                title={`Open item ${a.open_item_id.slice(0, 8)}…`}
                subtitle={`${a.kind} · ${a.accounting_date}`}
                trailingTop={
                  <MoneyText
                    amount={a.amount}
                    currency={a.currency ?? null}
                    variant="small"
                  />
                }
              />
            ))}
            {allocationsQ.isLoading ? <RowSkeleton /> : null}
            {!allocationsQ.isLoading && allocations.length === 0 ? (
              <NText variant="small" color={colors.textTertiary}>
                No allocations on the settlement record.
              </NText>
            ) : null}
          </CardShell>
        </View>
      ) : intentQ.error || paymentQ.error ? (
        <NText variant="small" color={colors.dangerDefault}>
          {(intentQ.error ?? paymentQ.error)?.message}
        </NText>
      ) : null}
    </ScreenShell>
  );
}

export default PaymentSettledScreen;
