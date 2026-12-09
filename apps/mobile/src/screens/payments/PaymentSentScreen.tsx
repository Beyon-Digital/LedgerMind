//! screen.payment-sent (native) — provider-accepted-not-settled. Polls the
//! intent until released, then the dispatch until SETTLED/FAILED — never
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
  NText,
  RowSkeleton,
  useTheme,
  SectionTitle,
} from "@finops/ui-native";

import { stale, workspaceKeys } from "../../lib/query";
import { useActiveTenant } from "../../lib/ui-hooks";
import {
  dispatchStage,
  getDispatchByIntent,
  getPaymentIntent,
  intentStage,
  parseTargets,
} from "../../lib/payments";
import { ScreenShell } from "../../components/shell";

const DISPATCH_LABEL: Record<string, string> = {
  accepted: "Accepted by the provider",
  submitted: "Submitted — waiting on settlement",
  settled: "Settled",
  failed: "Failed",
  returned: "Returned",
  none: "Waiting for the provider",
};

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

  const dispatchQ = useQuery({
    queryKey: workspaceKeys.paymentDispatch(intentId ?? "none", tenant),
    queryFn: ({ signal }) =>
      getDispatchByIntent(intentId!, intent?.entity_id, { signal }),
    enabled: !!intentId && intentStage(intent?.lifecycle) === "released",
    staleTime: stale.feed,
    refetchInterval: (q) => {
      const s = dispatchStage(q.state.data?.state);
      if (s === "settled" || s === "failed") return false;
      // SANDBOX settles in-transaction — intent carries payment_id with no
      // dispatch row ever written; stop polling the 404.
      return intent?.payment_id ? false : 3000;
    },
  });
  const dispatch = dispatchQ.data;
  const dStage = dispatchStage(dispatch?.state);
  // LIVE settles via provider_dispatches; sandbox settles on the intent.
  const settled = dStage === "settled" || !!intent?.payment_id;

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
              detail="The provider settled it."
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
              title={DISPATCH_LABEL[dStage]}
              aside={
                <Badge
                  tone={
                    dStage === "settled"
                      ? "success"
                      : dStage === "failed"
                        ? "danger"
                        : "info"
                  }
                >
                  {dispatch?.state ?? intent.lifecycle}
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
              {dispatch ? (
                <>
                  <Kv label="Provider" value={dispatch.provider} />
                  {dispatch.provider_ref ? (
                    <Kv label="Provider ref" value={dispatch.provider_ref} />
                  ) : null}
                  <Kv
                    label="Attempts"
                    value={String(dispatch.submission_attempts)}
                  />
                </>
              ) : null}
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

          {dStage === "failed" ? (
            <NoticeCard text="The provider rejected the send — the payment record shows the failure. No money left the account." />
          ) : null}
        </View>
      ) : null}
    </ScreenShell>
  );
}

function NoticeCard({ text }: { text: string }): React.JSX.Element {
  const { colors } = useTheme();
  return (
    <CardShell>
      <NText variant="body" color={colors.textSecondary}>
        {text}
      </NText>
    </CardShell>
  );
}

export default PaymentSentScreen;
