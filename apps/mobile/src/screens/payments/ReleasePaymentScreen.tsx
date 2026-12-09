//! screen.payment-release (native) — releaser claims the approved external
//! effect (`payments.release`). SANDBOX executes a deterministic fake
//! end-to-end and sends the user to payment-sent; LIVE parks RELEASE_DISABLED
//! — rendered honestly as a work item, never as a fake success.

import React, { useState } from "react";
import { View } from "react-native";
import { useLocalSearchParams, useRouter } from "expo-router";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Button,
  CardShell,
  EmptyState,
  FormField,
  Kv,
  Notice,
  RowSkeleton,
  NText,
  useTheme,
} from "@finops/ui-native";

import { stale, workspaceKeys } from "../../lib/query";
import { useActiveTenant } from "../../lib/ui-hooks";
import {
  commandErrorText,
  getPaymentIntent,
  intentStage,
  releasePayload,
  runV2Command,
} from "../../lib/payments";
import { DateField } from "../../components/date-field";
import { ScreenShell } from "../../components/shell";

export function ReleasePaymentScreen(): React.JSX.Element {
  const { colors } = useTheme();
  const router = useRouter();
  const qc = useQueryClient();
  const { intent: intentId } = useLocalSearchParams<{ intent?: string }>();
  const tenant = useActiveTenant();
  const [accountingDate, setAccountingDate] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [disabled, setDisabled] = useState<{
    workItemId: string | null;
  } | null>(null);

  const intentQ = useQuery({
    queryKey: workspaceKeys.paymentIntent(intentId ?? "none", tenant),
    queryFn: ({ signal }) => getPaymentIntent(intentId!, { signal }),
    enabled: !!intentId,
    staleTime: stale.feed,
  });
  const intent = intentQ.data;
  const stage = intentStage(intent?.lifecycle);

  const release = useMutation({
    mutationFn: async () =>
      runV2Command(
        "payments.release",
        releasePayload(
          intentId!,
          intent?.book_id ?? "",
          accountingDate || undefined,
        ),
        {
          bookId: intent?.book_id ?? null,
          recovery: {
            back: `/payments/release?intent=${intentId}`,
            open: (route) => router.push(route as never),
          },
        },
      ),
    onSuccess: async (out) => {
      setError(null);
      await qc.invalidateQueries({
        queryKey: workspaceKeys.paymentIntent(intentId ?? "none", tenant),
      });
      if (out.result.lifecycle === "RELEASE_DISABLED") {
        setDisabled({
          workItemId:
            typeof out.result.work_item_id === "string"
              ? out.result.work_item_id
              : null,
        });
        return;
      }
      router.replace(`/payments/sent?intent=${intentId}` as never);
    },
    onError: (e) => setError(commandErrorText(e)),
  });

  if (!intentId) {
    return (
      <ScreenShell route="/payments" title="Release payment">
        <CardShell>
          <EmptyState
            icon="payments"
            title="No payment selected"
            body="Open an approved payment to release it."
          />
        </CardShell>
      </ScreenShell>
    );
  }

  return (
    <ScreenShell route="/payments" title="Release payment">
      {intentQ.isLoading ? <RowSkeleton /> : null}
      {intentQ.error ? (
        <NText variant="small" color={colors.dangerDefault}>
          {intentQ.error.message}
        </NText>
      ) : null}
      {intent ? (
        <View style={{ gap: 14 }}>
          {error ? (
            <Notice tone="danger" title="Release did not go through">
              {error}
            </Notice>
          ) : null}
          {disabled ? (
            <Notice
              tone="warning"
              title="Release on hold — live sending is disabled"
            >
              {`The approved payment is recorded but no live transfer left. It is queued for manual handling${disabled.workItemId ? ` (see the Audit log, ${disabled.workItemId.slice(0, 8)}…)` : ""}.`}
            </Notice>
          ) : null}
          {intent.connector === "LIVE" && !disabled ? (
            <Notice tone="info" title="Live connector">
              Releasing sends real money through the configured provider.
            </Notice>
          ) : null}
          <CardShell icon="send" title="Release">
            <Kv label="Intent" value={intent.intent_id} />
            <Kv label="Value date" value={intent.value_date} />
            <Kv label="Connector" value={intent.connector} />
            <FormField
              label="Accounting date"
              hint="Optional — defaults to today."
            >
              <DateField
                value={accountingDate}
                placeholder="Pick the accounting date"
                required={false}
                onChange={setAccountingDate}
              />
            </FormField>
          </CardShell>
          {stage === "approved" && !disabled ? (
            <Button
              block
              size="lg"
              loading={release.isPending}
              disabled={release.isPending}
              onPress={() => release.mutate()}
            >
              Release payment
            </Button>
          ) : null}
          {stage !== "approved" && !disabled ? (
            <CardShell>
              <EmptyState
                icon="payments"
                title={
                  stage === "prepared"
                    ? "Waiting for approval"
                    : `Payment is ${intent.lifecycle.toLowerCase()}`
                }
                body={
                  stage === "prepared"
                    ? "A different person approves the intent before it can be released."
                    : "This payment is not releasable."
                }
                action={
                  stage === "released" ? (
                    <Button
                      size="sm"
                      onPress={() =>
                        router.replace(
                          `/payments/sent?intent=${intentId}` as never,
                        )
                      }
                    >
                      Track the send
                    </Button>
                  ) : undefined
                }
              />
            </CardShell>
          ) : null}
          {disabled ? (
            <Button
              block
              variant="secondary"
              onPress={() => router.replace("/payments" as never)}
            >
              Back to payments
            </Button>
          ) : null}
        </View>
      ) : null}
    </ScreenShell>
  );
}

export default ReleasePaymentScreen;
