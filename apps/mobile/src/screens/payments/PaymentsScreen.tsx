//! Payments landing (native) — the approver's queue plus the entry into
//! prepare. Mirrors web `PaymentsPage` / `PaymentApprovalQueue`.

import React from "react";
import { View } from "react-native";
import { useRouter } from "expo-router";
import { useQuery } from "@tanstack/react-query";
import {
  Button,
  CardShell,
  EmptyState,
  ListRow,
  MoneyText,
  NText,
  useTheme,
} from "@finops/ui-native";

import { stale, workspaceKeys } from "../../lib/query";
import { useActiveTenant } from "../../lib/ui-hooks";
import { isPaymentApproval, listApprovals } from "../../lib/payments";
import { ScreenShell } from "../../components/shell";

export function PaymentsScreen(): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const tenant = useActiveTenant();
  const approvals = useQuery({
    queryKey: workspaceKeys.approvals("requested", tenant),
    queryFn: ({ signal }) => listApprovals("REQUESTED", { signal }),
    staleTime: stale.feed,
  });
  const queue = (approvals.data?.items ?? []).filter(isPaymentApproval);

  return (
    <ScreenShell title="Payments">
      <View style={{ gap: 14 }}>
        <Button
          block
          icon="plus"
          onPress={() => router.push("/payments/prepare" as never)}
        >
          Prepare a payment
        </Button>
        <CardShell
          title="Waiting for approval"
          subtitle="Prepared payments that need a decision."
        >
          {queue.length ? (
            queue.map((a) => (
              <ListRow
                key={a.approval_id}
                icon="payments"
                title={
                  a.beneficiary_id
                    ? `Pay ${a.beneficiary_id.slice(0, 8)}…`
                    : "Payment"
                }
                subtitle={a.currency ? undefined : a.approval_id.slice(0, 12)}
                trailingTop={
                  a.amount && a.currency ? (
                    <MoneyText amount={a.amount} variant="strong" />
                  ) : undefined
                }
                onPress={() =>
                  router.push(
                    `/payments/approve?intent=${a.source_id ?? ""}&approval=${a.approval_id}` as never,
                  )
                }
              />
            ))
          ) : (
            <EmptyState
              title="Nothing waiting"
              body="Prepared payments land here for a different person to approve."
            />
          )}
          {approvals.error ? (
            <NText
              variant="small"
              color={colors.dangerDefault}
              style={{ marginTop: 8 }}
            >
              {approvals.error.message}
            </NText>
          ) : null}
        </CardShell>
      </View>
    </ScreenShell>
  );
}

export default PaymentsScreen;
