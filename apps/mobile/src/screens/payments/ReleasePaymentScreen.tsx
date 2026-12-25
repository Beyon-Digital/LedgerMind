//! screen.payment-release (native) — "Record payment": the person has paid an
//! approved bill themselves, and this posts it and settles its bills. The
//! app sends no money. A payment for a bank file is never recorded here: its
//! payment run pays it.

import React, { useState } from "react";
import { View } from "react-native";
import { useLocalSearchParams, useRouter } from "expo-router";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Button,
  CardShell,
  EmptyState,
  ErrorState,
  FormField,
  NText,
  Notice,
  RowSkeleton,
  useTheme,
} from "@finops/ui-native";

import { today } from "../../components/command-sheet";
import { DateField } from "../../components/date-field";
import { ScreenShell } from "../../components/shell";
import { payeeShown, stepRefusal, wayOf } from "../../lib/payment-words";
import {
  getPaymentIntent,
  intentStage,
  releasePayload,
  runV2Command,
} from "../../lib/payments";
import { purchaseKeys } from "../../lib/purchases";
import { invalidateLedgerWrites, stale, workspaceKeys } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import { ReferenceField } from "../paying/HandFields";
import { PayeeCheck, PaymentCard, usePaymentApproval } from "../paying/parts";

export function ReleasePaymentScreen(): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const qc = useQueryClient();
  const { intent: intentId } = useLocalSearchParams<{ intent?: string }>();
  const tenant = useActiveTenant();
  const [accountingDate, setAccountingDate] = useState(() => today());
  const [reference, setReference] = useState("");

  const intentQ = useQuery({
    queryKey: workspaceKeys.paymentIntent(intentId ?? "none", tenant),
    queryFn: ({ signal }) => getPaymentIntent(intentId!, { signal }),
    enabled: !!intentId,
    staleTime: stale.feed,
  });
  const intent = intentQ.data;
  const approvalQ = usePaymentApproval(intent);
  const payee = payeeShown(approvalQ.data);
  const way = wayOf(intent?.connector);
  const stage = intentStage(intent?.lifecycle);

  const record = useMutation({
    mutationFn: async () =>
      runV2Command(
        "payments.release",
        releasePayload(
          intentId!,
          intent!.book_id,
          accountingDate,
          intent!.paid_reference ? null : reference.trim(),
        ),
        {
          bookId: intent!.book_id,
          recovery: {
            back: `/payments/release?intent=${intentId}`,
            open: (route) => router.push(route as never),
          },
        },
      ),
    onSuccess: async (out) => {
      await Promise.all([
        qc.invalidateQueries({ queryKey: workspaceKeys.payments(tenant) }),
        qc.invalidateQueries({
          queryKey: [...workspaceKeys.tenant(tenant), "approvals"],
        }),
        // The bills it settles, and Payments made.
        qc.invalidateQueries({ queryKey: purchaseKeys.moneyOut(tenant) }),
        invalidateLedgerWrites(qc, tenant),
      ]);
      // Anything else is not recorded, and the payment says where it stands.
      if (out.result.lifecycle === "RELEASED_SANDBOX")
        router.replace(`/payments/sent?intent=${intentId}` as never);
    },
    onError: () => void intentQ.refetch(),
  });

  if (!intentId) {
    return (
      <ScreenShell route="/payments" title="Record payment">
        <EmptyState icon="payments" title="No payment selected" />
      </ScreenShell>
    );
  }

  return (
    <ScreenShell route="/payments" title="Record payment">
      {intentQ.isLoading ? (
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
          <PaymentCard intent={intent} vendor={payee.vendor} />
          <PayeeCheck payee={payee} way={way} />
          {record.error ? (
            <Notice tone="danger" title="Not recorded">
              {stepRefusal(record.error)}
            </Notice>
          ) : null}
          {stage === "approved" && way === "self" ? (
            <>
              <CardShell icon="check" title="Once it’s paid">
                <NText
                  variant="small"
                  color={colors.textSecondary}
                  style={{ marginBottom: 14 }}
                >
                  No money is sent.
                </NText>
                <FormField label="Paid on">
                  <DateField
                    label="Paid on"
                    value={accountingDate}
                    onChange={setAccountingDate}
                  />
                </FormField>
                {intent.paid_reference ? null : (
                  <ReferenceField
                    paidBy={intent.paid_by}
                    value={reference}
                    onChange={setReference}
                  />
                )}
              </CardShell>
              <Button
                block
                size="lg"
                loading={record.isPending}
                disabled={record.isPending || !accountingDate}
                onPress={() => record.mutate()}
              >
                Record payment
              </Button>
            </>
          ) : stage === "approved" ? (
            <Notice tone="info">Payment runs are made on the web.</Notice>
          ) : stage === "released" ? (
            <Button
              block
              onPress={() =>
                router.replace(`/payments/sent?intent=${intentId}` as never)
              }
            >
              View payment
            </Button>
          ) : null}
        </View>
      )}
    </ScreenShell>
  );
}

export default ReleasePaymentScreen;
