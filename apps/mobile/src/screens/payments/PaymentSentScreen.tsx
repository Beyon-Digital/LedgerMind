//! screen.payment-sent (native) — a payment after its last step: recorded, in a
//! bank file, or wherever else it stands. It is recorded when the books hold it.

import React from "react";
import { View } from "react-native";
import { useLocalSearchParams, useRouter } from "expo-router";
import { useQuery } from "@tanstack/react-query";
import { formatAmount } from "@finops/api-client";
import {
  Button,
  CompletionHero,
  EmptyState,
  ErrorState,
  RowSkeleton,
} from "@finops/ui-native";

import { ScreenShell } from "../../components/shell";
import { payeeShown } from "../../lib/payment-words";
import { getPaymentIntent } from "../../lib/payments";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import { PaymentCard, usePaymentApproval } from "../paying/parts";

export function PaymentSentScreen(): React.JSX.Element {
  const router = useRouter();
  const { intent: intentId } = useLocalSearchParams<{ intent?: string }>();
  const tenant = useActiveTenant();
  const intentQ = useQuery({
    queryKey: workspaceKeys.paymentIntent(intentId ?? "none", tenant),
    queryFn: ({ signal }) => getPaymentIntent(intentId!, { signal }),
    enabled: !!intentId,
    staleTime: stale.feed,
  });
  const intent = intentQ.data;
  const approvalQ = usePaymentApproval(intent);

  return (
    <ScreenShell route="/payments" title="Payment">
      {!intentId ? (
        <EmptyState icon="payments" title="No payment selected" />
      ) : intentQ.isLoading ? (
        <RowSkeleton />
      ) : !intent ? (
        <ErrorState
          title={
            intentQ.error ? "Couldn’t load the payment" : "Payment not found"
          }
          body={intentQ.error ? queryError(intentQ.error) : undefined}
          onRetry={intentQ.error ? () => void intentQ.refetch() : undefined}
        />
      ) : (
        <View style={{ gap: 14 }}>
          {intent.payment_id ? (
            <CompletionHero
              title="Payment recorded"
              detail={formatAmount(intent.total, intent.currency)}
              primaryAction={
                <Button
                  block
                  onPress={() =>
                    router.replace(
                      `/payments/settled?intent=${intentId}` as never,
                    )
                  }
                >
                  View payment
                </Button>
              }
            />
          ) : null}
          <PaymentCard
            intent={intent}
            vendor={payeeShown(approvalQ.data).vendor}
          />
        </View>
      )}
    </ScreenShell>
  );
}

export default PaymentSentScreen;
