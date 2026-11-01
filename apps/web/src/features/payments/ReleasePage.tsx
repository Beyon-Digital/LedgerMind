//! screen.payment-release (decision, role=releaser) — "Payment release".
//!
//! Claims the approved external effect via `payments.release {intent_id,
//! book_id, accounting_date}`. LIVE connectors park RELEASE_DISABLED — that
//! state renders honestly here. A lost/unknown command response routes to
//! screen.unknown via routeCommandError (NEVER re-submits a fresh payment);
//! after a successful release we still read `settlements/get_intent` and
//! `integrations/get_dispatch_by_intent` for the DEFINITIVE status before
//! showing sent — no optimistic success.

import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Button,
  EmptyState,
  FormField,
  PageHeader,
  RowSkeleton,
  Spinner,
  Text,
  TextField,
} from "@finops/ui";

import { navigate } from "../../lib/router";
import { stale, workspaceKeys } from "../../lib/query";
import { Card, ErrorState } from "../common/States";
import { DecisionKv, DecisionScaffold } from "../common/DecisionScaffold";
import {
  commandErrorText,
  getPaymentIntent,
  intentStage,
  lifecycleLabel,
  releasePayload,
  runV2Command,
} from "./paymentsLib";

function params(): URLSearchParams {
  return new URLSearchParams(window.location.search);
}

export function ReleasePaymentPage(): React.JSX.Element {
  const qc = useQueryClient();
  const intentId = params().get("intent");
  const [accountingDate, setAccountingDate] = useState(() => new Date().toISOString().slice(0, 10));
  const [submitError, setSubmitError] = useState<string | null>(null);
  const [disabledWorkItem, setDisabledWorkItem] = useState<string | null>(null);

  const intentQ = useQuery({
    queryKey: workspaceKeys.paymentIntent(intentId ?? ""),
    queryFn: ({ signal }) => getPaymentIntent(intentId!, { signal }),
    enabled: !!intentId,
    staleTime: stale.feed,
  });

  const release = useMutation({
    mutationFn: async () =>
      runV2Command(
        "payments.release",
        releasePayload(intentId!, intentQ.data!.book_id, accountingDate),
        { bookId: intentQ.data!.book_id, back: `/app/money/payments/release?intent=${intentId}` },
      ),
    onSuccess: async (out) => {
      setSubmitError(null);
      await qc.invalidateQueries({ queryKey: workspaceKeys.books() });
      const lifecycle = typeof out.result.lifecycle === "string" ? out.result.lifecycle : null;
      if (lifecycle === "RELEASE_DISABLED") {
        // Honest parked state — the server created a payables-queue work item.
        setDisabledWorkItem(
          typeof out.result.work_item_id === "string" ? out.result.work_item_id : "created",
        );
        return;
      }
      // Released: the sent surface polls intent+dispatch for a definitive
      // provider state before claiming anything.
      navigate(`/app/money/payments/sent?intent=${intentId}`);
    },
    onError: (e) => setSubmitError(commandErrorText(e)),
  });

  const intent = intentQ.data;
  const stage = intentStage(intent?.lifecycle);

  if (!intentId) {
    return (
      <div className="lm-page">
        <PageHeader title="Payment release" />
        <Card>
          <EmptyState
            icon="payments"
            title="No payment selected"
            body="Open a prepared-and-approved payment from the payments list."
            action={
              <Button size="sm" onClick={() => navigate("/app/tools/payments")}>
                Open payments
              </Button>
            }
          />
        </Card>
      </div>
    );
  }

  if (intentQ.error) {
    return (
      <div className="lm-page">
        <PageHeader title="Payment release" />
        <ErrorState error={intentQ.error} onRetry={() => intentQ.refetch()} />
      </div>
    );
  }
  if (intentQ.isLoading || !intent) {
    return (
      <div className="lm-page">
        <PageHeader title="Payment release" />
        <Card>
          <RowSkeleton />
        </Card>
      </div>
    );
  }

  const releasable = stage === "approved";
  const sandbox = intent.connector === "SANDBOX";

  return (
    <div className="lm-page">
      <PageHeader
        title="Payment release"
        subtitle={
          releasable
            ? "The approval is recorded — releasing sends the payment to the connector."
            : lifecycleLabel(intent.lifecycle)
        }
      />
      <DecisionScaffold
        title={sandbox ? "Release via sandbox connector" : "Release to the provider"}
        body={
          releasable
            ? "This is the step that moves money — it cannot be undone from here."
            : `This payment is ${lifecycleLabel(intent.lifecycle).toLowerCase()}.`
        }
        amount={intent.total}
        currency={intent.currency}
        status={lifecycleLabel(intent.lifecycle)}
        statusTone={releasable ? "accent" : stage === "released" ? "success" : "neutral"}
        notice={
          submitError
            ? { tone: "danger", title: "Release not recorded", body: submitError }
            : disabledWorkItem
              ? {
                  tone: "warning",
                  title: "Live release is disabled for this workspace",
                  body: `The provider connection isn't live, so the payment parked instead of sending. A work item (${disabledWorkItem.slice(0, 8)}…) is queued in payables — nothing was sent to a bank.`,
                }
              : !sandbox
                ? {
                    tone: "info",
                    title: "Live connector",
                    body: "This intent was prepared on the LIVE connector — release dispatches through the provider.",
                  }
                : null
        }
        actions={[
          {
            label: "Back",
            onPress: () => navigate("/app/tools/payments"),
            variant: "ghost",
          },
          {
            label: "Release payment",
            onPress: () => release.mutate(),
            variant: "primary",
            disabled: !releasable || release.isPending || !!disabledWorkItem,
            loading: release.isPending,
          },
        ]}
      >
        <div style={{ display: "flex", gap: 24, flexWrap: "wrap", marginTop: 14 }}>
          <DecisionKv label="Approved via" value={`approval ${intent.approval_id?.slice(0, 8)}…`} />
          <DecisionKv label="Value date" value={intent.value_date} />
          <DecisionKv label="Connector" value={intent.connector} />
          <DecisionKv label="Digest" value={`${intent.intent_digest.slice(0, 12)}…`} />
        </div>
        {releasable ? (
          <FormField
            label="Accounting date"
            required
            hint="Posting date for the settlement journal — a closed period blocks the release."
            style={{ marginTop: 14, maxWidth: 240 }}
          >
            <TextField
              type="date"
              size="lg"
              value={accountingDate}
              onChange={(e) => setAccountingDate(e.target.value)}
              aria-label="Accounting date"
            />
          </FormField>
        ) : null}
        {release.isPending ? (
          <div style={{ display: "flex", alignItems: "center", gap: 10, marginTop: 14 }}>
            <Spinner />
            <Text variant="small" color="secondary">
              Releasing and reading the recorded result…
            </Text>
          </div>
        ) : null}
        {stage === "released" && !disabledWorkItem ? (
          <EmptyState
            icon="check"
            title="Already released"
            body="This payment already left — open its live status."
            action={
              <Button
                size="sm"
                onClick={() => navigate(`/app/money/payments/sent?intent=${intentId}`)}
              >
                Track status
              </Button>
            }
          />
        ) : null}
        {stage === "closed" ? (
          <EmptyState
            icon="warning"
            title={lifecycleLabel(intent.lifecycle)}
            body="This payment is no longer releasable."
          />
        ) : null}
      </DecisionScaffold>
    </div>
  );
}
