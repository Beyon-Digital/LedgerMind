//! screen.payment-sent (native) — provider-accepted-not-settled. Polls the
//! intent until released, then the recorded payment — never
//! optimistic about money movement.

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
  RowSkeleton,
  SectionTitle,
} from "@finops/ui-native";

import { stale, workspaceKeys } from "../../lib/query";
import { useActiveTenant } from "../../lib/ui-hooks";
import {
  getPaymentIntent,
  intentStage,
  parseTargets,
} from "../../lib/payments";
import { ScreenShell } from "../../components/shell";

export function PaymentSentScreen(): React.JSX.Element {
  const router = useRouter();
  const { intent: intentId } = useLocalSearchParams<{ intent?: string }>();
  const tenant = useActiveTenant();

  const intentQ = useQuery({
    queryKey: workspaceKeys.paymentIntent(intentId ?? "none", tenant),
    queryFn: ({ signal }) => getPaymentIntent(intentId!, { signal }),
    enabled: !!intentId,
    staleTime: stale.feed,
    refetchInterval: (q) =>
      intentStage(q.state.data?.lifecycle) === "released" ? false : 3000,
  });
  const intent = intentQ.data;

  const settled = !!intent?.payment_id;

  if (!intentId) {
    return (
      <ScreenShell route="/payments" title="Payment sent">
        <CardShell>
          <EmptyState
            icon="payments"
            title="No payment selected"
            body="Released payments land here while the provider settles them."
          />
        </CardShell>
      </ScreenShell>
    );
  }

  return (
    <ScreenShell route="/payments" title="Payment sent">
      {intentQ.isLoading ? <RowSkeleton /> : null}
      {intent ? (
        <View style={{ gap: 14 }}>
          {settled ? (
            <CompletionHero
              title="Payment sent"
              detail="The books are updated."
              primaryAction={
                <Button
                  block
                  onPress={() =>
                    router.replace(
                      `/payments/settled?intent=${intentId}` as never,
                    )
                  }
                >
                  View settled payment
                </Button>
              }
            >
              {intent.total_amount ? (
                <MoneyText
                  amount={intent.total_amount}
                  currency={intent.currency ?? null}
                  variant="money"
                />
              ) : null}
            </CompletionHero>
          ) : null}
          <CardShell>
            <SectionTitle
              icon="payments"
              title={settled ? "Recorded" : "Waiting"}
              aside={
                <Badge tone={settled ? "success" : "info"}>
                  {intent.lifecycle}
                </Badge>
              }
            />
            <View style={{ marginTop: 10 }}>
              {intent.total_amount ? (
                <Kv
                  label="Amount"
                  value={
                    <MoneyText
                      amount={intent.total_amount}
                      currency={intent.currency ?? null}
                      variant="strong"
                    />
                  }
                />
              ) : null}
              <Kv label="Beneficiary" value={intent.beneficiary_id} />
              <Kv label="Value date" value={intent.value_date} />
            </View>
          </CardShell>

          <CardShell icon="receipt" title="Bills covered">
            {parseTargets(intent.targets).map((t) => (
              <ListRow
                key={t.open_item_id}
                icon="receipt"
                title={`Open item ${t.open_item_id.slice(0, 8)}…`}
                trailingTop={
                  <MoneyText
                    amount={t.amount}
                    currency={intent.currency ?? null}
                    variant="small"
                  />
                }
              />
            ))}
          </CardShell>
        </View>
      ) : null}
    </ScreenShell>
  );
}

export default PaymentSentScreen;
