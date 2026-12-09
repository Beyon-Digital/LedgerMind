//! screen.payment-approve (native) — approver's decision on a prepared
//! intent. Self-approval is a designed blocked path (server returns
//! `command:workflow:self_approval` FORBIDDEN — rendered verbatim). Reject
//! requires nothing but keeps the reason verbatim.

import React, { useState } from "react";
import { View } from "react-native";
import { useLocalSearchParams, useRouter } from "expo-router";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Badge,
  Button,
  CardShell,
  EmptyState,
  FormField,
  Kv,
  MoneyText,
  NText,
  Notice,
  RowSkeleton,
  TextField,
  useTheme,
  SectionTitle,
} from "@finops/ui-native";

import { stale, workspaceKeys } from "../../lib/query";
import { useActiveTenant } from "../../lib/ui-hooks";
import {
  approvePayload,
  commandErrorText,
  getPaymentIntent,
  intentStage,
  parseTargets,
  runV2Command,
} from "../../lib/payments";
import { ScreenShell } from "../../components/shell";

export function ApprovePaymentScreen(): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const qc = useQueryClient();
  const { intent: intentId } = useLocalSearchParams<{ intent?: string }>();
  const tenant = useActiveTenant();
  const [rejecting, setRejecting] = useState(false);
  const [reason, setReason] = useState("");
  const [error, setError] = useState<string | null>(null);

  const intentQ = useQuery({
    queryKey: workspaceKeys.paymentIntent(intentId ?? "none", tenant),
    queryFn: ({ signal }) => getPaymentIntent(intentId!, { signal }),
    enabled: !!intentId,
    staleTime: stale.feed,
  });
  const intent = intentQ.data;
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
    onSuccess: async (_out, decision) => {
      setError(null);
      await qc.invalidateQueries({
        queryKey: workspaceKeys.paymentIntent(intentId ?? "none", tenant),
      });
      await qc.invalidateQueries({
        queryKey: workspaceKeys.approvals("requested", tenant),
      });
      if (decision === "APPROVE")
        router.replace(`/payments/release?intent=${intentId}` as never);
      else router.replace("/payments" as never);
    },
    onError: (e) => setError(commandErrorText(e)),
  });

  if (!intentId) {
    return (
      <ScreenShell route="/payments" title="Approve payment">
        <CardShell>
          <EmptyState
            icon="payments"
            title="No payment selected"
            body="Open a prepared payment from the payments queue."
            action={
              <Button
                size="sm"
                onPress={() => router.replace("/payments" as never)}
              >
                Open payments
              </Button>
            }
          />
        </CardShell>
      </ScreenShell>
    );
  }

  return (
    <ScreenShell route="/payments" title="Approve payment">
      {intentQ.isLoading ? <RowSkeleton /> : null}
      {intentQ.error ? (
        <NText variant="small" color={colors.dangerDefault}>
          {intentQ.error.message}
        </NText>
      ) : null}
      {intent ? (
        <View style={{ gap: 14 }}>
          {error ? (
            <Notice tone="danger" title="Decision not recorded">
              {error}
            </Notice>
          ) : null}
          <CardShell>
            <SectionTitle
              icon="payments"
              title="Payment intent"
              aside={
                <Badge
                  tone={
                    stage === "prepared"
                      ? "warning"
                      : stage === "approved"
                        ? "info"
                        : "neutral"
                  }
                >
                  {intent.lifecycle}
                </Badge>
              }
            />
            <View style={{ marginTop: 10, gap: 2 }}>
              <Kv label="Intent" value={intent.intent_id} />
              <Kv label="Value date" value={intent.value_date} />
              <Kv label="Connector" value={intent.connector} />
              {intent.total_amount ? (
                <Kv
                  label="Total"
                  value={
                    <MoneyText
                      amount={intent.total_amount}
                      currency={intent.currency ?? null}
                      variant="strong"
                    />
                  }
                />
              ) : null}
            </View>
            {parseTargets(intent.targets).map((t) => (
              <Kv
                key={t.open_item_id}
                label={`Bill ${t.open_item_id.slice(0, 8)}…`}
                value={
                  <MoneyText
                    amount={t.amount}
                    currency={intent.currency ?? null}
                    variant="small"
                  />
                }
              />
            ))}
          </CardShell>

          {stage === "prepared" ? (
            <>
              {rejecting ? (
                <FormField label="Reason (optional)">
                  <TextField
                    value={reason}
                    onChangeText={setReason}
                    placeholder="Why reject it?"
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
                    loading={decide.isPending}
                    disabled={decide.isPending}
                    onPress={() => decide.mutate("APPROVE")}
                  >
                    Approve
                  </Button>
                </View>
              </View>
            </>
          ) : (
            <CardShell>
              <EmptyState
                icon="payments"
                title={
                  stage === "approved"
                    ? "Already approved"
                    : `Payment is ${intent.lifecycle.toLowerCase()}`
                }
                body={
                  stage === "approved"
                    ? "It's ready to release."
                    : "This intent is no longer waiting on a decision."
                }
                action={
                  stage === "approved" ? (
                    <Button
                      size="sm"
                      onPress={() =>
                        router.replace(
                          `/payments/release?intent=${intentId}` as never,
                        )
                      }
                    >
                      Go to release
                    </Button>
                  ) : undefined
                }
              />
            </CardShell>
          )}
        </View>
      ) : null}
    </ScreenShell>
  );
}

export default ApprovePaymentScreen;
