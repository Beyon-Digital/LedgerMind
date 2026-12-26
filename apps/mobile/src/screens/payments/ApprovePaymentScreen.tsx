//! screen.payment-approve (native) — approve or reject a prepared payment. The
//! account it goes to and the name a bank file will state, or how a person pays
//! it and their reference, stand above the buttons. Afterwards a payment
//! the person makes themselves is recorded, and one for a bank file waits here
//! for a payment run.

import React, { useState } from "react";
import { View } from "react-native";
import { useLocalSearchParams, useRouter } from "expo-router";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Button,
  EmptyState,
  ErrorState,
  FormField,
  Notice,
  RowSkeleton,
  TextField,
} from "@finops/ui-native";

import { ScreenShell } from "../../components/shell";
import {
  payeeKnown,
  payeeShown,
  stepRefusal,
  wayOf,
} from "../../lib/payment-words";
import {
  approvePayload,
  getPaymentIntent,
  intentStage,
  runV2Command,
} from "../../lib/payments";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import { PayeeCheck, PaymentCard, usePaymentApproval } from "../paying/parts";

export function ApprovePaymentScreen(): React.JSX.Element {
  const router = useRouter();
  const qc = useQueryClient();
  const { intent: intentId } = useLocalSearchParams<{ intent?: string }>();
  const tenant = useActiveTenant();
  const [rejecting, setRejecting] = useState(false);
  const [reason, setReason] = useState("");

  const intentQ = useQuery({
    queryKey: workspaceKeys.paymentIntent(intentId ?? "none", tenant),
    queryFn: ({ signal }) => getPaymentIntent(intentId!, { signal }),
    enabled: !!intentId,
    staleTime: stale.feed,
  });
  const intent = intentQ.data;
  const approvalQ = usePaymentApproval(intent);
  const way = wayOf(intent?.connector);
  const payee = payeeShown(approvalQ.data);
  const known = payeeKnown(payee, way);
  const stage = intentStage(intent?.lifecycle);

  const decide = useMutation({
    mutationFn: async (decision: "APPROVE" | "REJECT") =>
      runV2Command(
        "payments.approve",
        approvePayload(intentId!, decision, reason.trim() || null),
        {
          bookId: intent?.book_id ?? null,
          recovery: {
            back: `/payments/approve?intent=${intentId}`,
            open: (route) => router.push(route as never),
          },
        },
      ),
    onSuccess: async (out, decision) => {
      await Promise.all([
        qc.invalidateQueries({ queryKey: workspaceKeys.payments(tenant) }),
        qc.invalidateQueries({
          queryKey: [...workspaceKeys.tenant(tenant), "approvals"],
        }),
        qc.invalidateQueries({ queryKey: workspaceKeys.needsYou(tenant) }),
      ]);
      if (decision === "REJECT") router.replace("/payments" as never);
      else if (way === "self" && out.result.lifecycle === "APPROVED")
        router.replace(`/payments/release?intent=${intentId}` as never);
    },
    // The payment may be what changed: show it as it is now.
    onError: () => {
      void intentQ.refetch();
      void approvalQ.refetch();
    },
  });

  if (!intentId) {
    return (
      <ScreenShell route="/payments" title="Approve payment">
        <EmptyState
          icon="payments"
          title="No payment selected"
          action={
            <Button
              size="sm"
              onPress={() => router.replace("/payments" as never)}
            >
              Open payments
            </Button>
          }
        />
      </ScreenShell>
    );
  }

  return (
    <ScreenShell route="/payments" title="Approve payment">
      {intentQ.isLoading || approvalQ.isLoading ? (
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
          {stage === "prepared" && !known ? (
            approvalQ.error ? (
              <Notice
                tone="danger"
                action={
                  <Button
                    variant="ghost"
                    size="sm"
                    onPress={() => void approvalQ.refetch()}
                  >
                    Try again
                  </Button>
                }
              >
                {way === "file"
                  ? "Couldn’t load the account it is paid to."
                  : "Couldn’t load who it is paid to."}
              </Notice>
            ) : (
              <Notice tone="warning">
                {stepRefusal(new Error("payee_name_not_shown"))}
              </Notice>
            )
          ) : null}
          {decide.error ? (
            <Notice tone="danger" title="Not decided">
              {stepRefusal(decide.error)}
            </Notice>
          ) : null}
          {stage === "prepared" && decide.data?.result.pending ? (
            <Notice tone="info">
              You approved it. Somebody else has to approve it too.
            </Notice>
          ) : stage === "prepared" ? (
            <>
              {rejecting ? (
                <FormField label="Reason">
                  <TextField
                    accessibilityLabel="Reason"
                    placeholder="Optional"
                    value={reason}
                    onChangeText={setReason}
                  />
                </FormField>
              ) : null}
              <View style={{ flexDirection: "row", gap: 10 }}>
                <View style={{ flex: 1 }}>
                  <Button
                    variant="danger"
                    block
                    disabled={decide.isPending}
                    onPress={() =>
                      rejecting ? decide.mutate("REJECT") : setRejecting(true)
                    }
                  >
                    {rejecting ? "Confirm reject" : "Reject"}
                  </Button>
                </View>
                <View style={{ flex: 1 }}>
                  <Button
                    block
                    loading={decide.isPending && decide.variables === "APPROVE"}
                    disabled={decide.isPending || !known}
                    onPress={() => decide.mutate("APPROVE")}
                  >
                    Approve
                  </Button>
                </View>
              </View>
            </>
          ) : stage === "approved" && way === "self" ? (
            <Button
              block
              onPress={() =>
                router.replace(`/payments/release?intent=${intentId}` as never)
              }
            >
              Record payment
            </Button>
          ) : stage === "approved" ? (
            <Notice tone="info">Payment runs are made on the web.</Notice>
          ) : null}
        </View>
      )}
    </ScreenShell>
  );
}

export default ApprovePaymentScreen;
