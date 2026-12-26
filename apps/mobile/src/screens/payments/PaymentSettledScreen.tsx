//! screen.payment-settled (native) — a payment the books hold, and the bills it
//! settled.

import React from "react";
import { View } from "react-native";
import { useLocalSearchParams, useRouter } from "expo-router";
import { useQuery } from "@tanstack/react-query";
import { formatAmount } from "@finops/api-client";
import {
  Button,
  CardShell,
  CompletionHero,
  EmptyState,
  ErrorState,
  Kv,
  ListRow,
  RowSkeleton,
} from "@finops/ui-native";

import { ScreenShell } from "../../components/shell";
import {
  WIRE_WAY,
  givenReference,
  methodWords,
  payeeShown,
  referenceLabel,
} from "../../lib/payment-words";
import {
  getPaymentIntent,
  getPaymentRecord,
  listSettlementAllocations,
} from "../../lib/payments";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { useBillNumbers, usePaymentApproval } from "../paying/parts";

export function PaymentSettledScreen(): React.JSX.Element {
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
  const approvalQ = usePaymentApproval(intentQ.data);
  const resolvedPaymentId = paymentId ?? intentQ.data?.payment_id ?? null;
  const paymentQ = useQuery({
    queryKey: workspaceKeys.paymentRecord(resolvedPaymentId ?? "none", tenant),
    queryFn: ({ signal }) => getPaymentRecord(resolvedPaymentId!, { signal }),
    enabled: !!resolvedPaymentId,
    staleTime: stale.feed,
  });
  const payment = paymentQ.data;
  const settlementId = payment?.settlement_id ?? null;
  const allocationsQ = useQuery({
    queryKey: [
      ...workspaceKeys.paymentRecord(resolvedPaymentId ?? "none", tenant),
      "allocations",
    ],
    queryFn: ({ signal }) =>
      listSettlementAllocations(settlementId!, { signal }),
    enabled: !!settlementId,
    staleTime: stale.feed,
  });
  const allocations = allocationsQ.data?.items ?? [];
  const numbers = useBillNumbers(
    [...new Set(allocations.map((each) => each.open_item_id))],
    intentQ.data?.book_id ?? payment?.book_id ?? null,
  );

  if (!intentId && !paymentId) {
    return (
      <ScreenShell route="/payments" title="Payment">
        <EmptyState icon="payments" title="No payment selected" />
      </ScreenShell>
    );
  }

  const error = intentQ.error ?? paymentQ.error;
  const amount = payment?.amount
    ? formatAmount(payment.amount, payment.currency)
    : undefined;
  const vendor = payeeShown(approvalQ.data).vendor;
  // A payment made by hand has a reference the server made up, not the bank's.
  const bankReference =
    payment?.channel === WIRE_WAY.self ? null : (payment?.provider_ref ?? null);
  const how = methodWords(payment?.method);
  const reference = givenReference(payment?.reference);
  return (
    <ScreenShell route="/payments" title="Payment">
      {intentQ.isLoading || paymentQ.isLoading ? (
        <RowSkeleton />
      ) : !payment ? (
        <ErrorState
          title={error ? "Couldn’t load the payment" : "Not recorded yet"}
          body={error ? queryError(error) : undefined}
          onRetry={
            error
              ? () => {
                  void intentQ.refetch();
                  void paymentQ.refetch();
                }
              : undefined
          }
        />
      ) : (
        <View style={{ gap: 14 }}>
          {payment.lifecycle === "REVERSED" ? (
            <CardShell
              icon="refresh"
              title="Payment reversed"
              subtitle={amount}
            >
              {null}
            </CardShell>
          ) : (
            <CompletionHero
              title="Payment recorded"
              detail={amount}
              primaryAction={
                <Button block onPress={() => router.push("/payments" as never)}>
                  Open payments
                </Button>
              }
            />
          )}
          <CardShell icon="payments" title="Payment">
            {vendor ? <Kv label="Vendor" value={vendor} /> : null}
            {payment.accounting_date ? (
              <Kv label="Date" value={shortDate(payment.accounting_date)} />
            ) : null}
            {how ? <Kv label="How it was paid" value={how} /> : null}
            {reference ? (
              <Kv label={referenceLabel(payment.method)} value={reference} />
            ) : null}
            {bankReference && bankReference !== reference ? (
              <Kv label="Bank reference" value={bankReference} />
            ) : null}
            {payment.unapplied_amount != null ? (
              <Kv
                label="Unapplied"
                value={formatAmount(payment.unapplied_amount, payment.currency)}
              />
            ) : null}
            {payment.journal_id ? (
              <ListRow
                icon="book"
                title="Journal entry"
                onPress={() =>
                  router.push(`/journal/${payment.journal_id}` as never)
                }
              />
            ) : null}
          </CardShell>
          {allocations.length > 0 ? (
            <CardShell icon="receipt" title="What it settled">
              {allocations.map((each) => (
                <Kv
                  key={each.allocation_id}
                  label={[
                    numbers.get(each.open_item_id) ?? "Bill",
                    /revers/i.test(each.kind) ? "Reversed" : null,
                  ]
                    .filter(Boolean)
                    .join(" · ")}
                  value={formatAmount(each.amount, each.currency)}
                />
              ))}
            </CardShell>
          ) : null}
        </View>
      )}
    </ScreenShell>
  );
}

export default PaymentSettledScreen;
