//! screen.payment-sent (workspace: provider-accepted-not-settled) —
//! "Sent, awaiting bank".
//!
//! Polls `settlements/get_intent` + `integrations/get_dispatch_by_intent`
//! until the dispatch lands in a terminal state — the payment screen only
//! renders what the wire actually reports. SETTLED hands off to
//! screen.payment-settled; FAILED/REFUNDED/CHARGEBACK render verbatim.
//!
//! Route: `/app/money/payments/sent?intent=<id>`.

import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Badge, Button, Divider, Kv, PageHeader, RecordRow, Spinner, Text } from "@finops/ui";

import { navigate } from "../../lib/router";
import { workspaceKeys } from "../../lib/query";
import { Card, EmptyState as SharedEmpty, ErrorState } from "../common/States";
import {
  dispatchStage,
  getDispatchByIntent,
  getPaymentIntent,
  intentStage,
  lifecycleLabel,
  parseTargets,
  type PaymentIntent,
} from "./paymentsLib";

function params(): URLSearchParams {
  return new URLSearchParams(window.location.search);
}

const DISPATCH_LABEL: Record<string, string> = {
  none: "Not dispatched",
  accepted: "Provider accepted",
  submitted: "Sent — awaiting bank",
  settled: "Settled",
  failed: "Failed",
};

export function PaymentSentPage(): React.JSX.Element {
  const intentId = params().get("intent");

  const intentQ = useQuery({
    queryKey: workspaceKeys.paymentIntent(intentId ?? ""),
    queryFn: ({ signal }) => getPaymentIntent(intentId!, { signal }),
    enabled: !!intentId,
    // Release is still settling — keep the record fresh until terminal.
    refetchInterval: (q) => {
      const stage = intentStage((q.state.data as { lifecycle?: string } | null)?.lifecycle);
      return stage === "released" ? false : 3000;
    },
    staleTime: 0,
  });
  const qc = useQueryClient();
  const dispatchQ = useQuery({
    queryKey: workspaceKeys.paymentDispatch(intentId ?? ""),
    queryFn: ({ signal }) => getDispatchByIntent(intentId!, null, { signal }),
    enabled: !!intentId,
    refetchInterval: (q) => {
      const st = dispatchStage((q.state.data as { state?: string } | null)?.state);
      if (st === "settled" || st === "failed") return false;
      // SANDBOX settles in-transaction — the intent carries payment_id but
      // no provider_dispatches row is ever written; stop polling the 404.
      const i = qc.getQueryData<PaymentIntent | null>(workspaceKeys.paymentIntent(intentId ?? ""));
      return i?.payment_id ? false : 3000;
    },
    staleTime: 0,
  });

  if (!intentId) {
    return (
      <div className="lm-page">
        <PageHeader title="Sent, awaiting bank" />
        <Card>
          <SharedEmpty
            title="No payment selected"
            body="Open a released payment from the payments list."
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

  const intent = intentQ.data;
  const dispatch = dispatchQ.data;
  const dsp = dispatchStage(dispatch?.state);
  const stage = intentStage(intent?.lifecycle);

  if (intentQ.error || dispatchQ.error) {
    return (
      <div className="lm-page">
        <PageHeader title="Sent, awaiting bank" />
        <ErrorState
          error={intentQ.error ?? dispatchQ.error}
          onRetry={() => {
            intentQ.refetch();
            dispatchQ.refetch();
          }}
        />
      </div>
    );
  }

  // A provider dispatch is the LIVE path to SETTLED; the sandbox connector
  // settles in-transaction and the intent itself carries payment_id — either
  // is definitive, neither is optimistic.
  const paymentId = dispatch?.payment_id ?? intent?.payment_id ?? null;
  const settled = dsp === "settled" || (stage === "released" && !!paymentId);
  const failed = dsp === "failed";

  return (
    <div className="lm-page">
      <PageHeader
        title={
          settled
            ? "Bank confirms payment"
            : failed
              ? "Payment failed at the provider"
              : "Sent, awaiting bank"
        }
        subtitle={
          intent ? `Released ${intent.value_date} via ${intent.connector.toLowerCase()}` : undefined
        }
        actions={
          settled && paymentId ? (
            <Button
              size="md"
              onClick={() => navigate(`/app/money/payments/settled?intent=${intentId}`)}
            >
              View settled payment
            </Button>
          ) : undefined
        }
      />

      <Card style={{ marginTop: 8 }}>
        {!intent ? (
          <Spinner />
        ) : (
          <>
            <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between" }}>
              <Text variant="heading" color="primary">
                {DISPATCH_LABEL[dsp === "none" ? (stage === "released" ? "accepted" : dsp) : dsp]}
              </Text>
              <Badge tone={settled ? "success" : failed ? "danger" : "accent"}>
                {dispatch?.state ?? lifecycleLabel(intent.lifecycle)}
              </Badge>
            </div>
            {!settled && !failed ? (
              <div style={{ display: "flex", alignItems: "center", gap: 10, marginTop: 12 }}>
                <Spinner />
                <Text variant="body" color="secondary">
                  The provider has it — we&apos;re watching for the bank&apos;s settlement. This
                  page updates itself; nothing needs resubmitting.
                </Text>
              </div>
            ) : null}
            {failed ? (
              <Text variant="body" color="secondary" style={{ display: "block", marginTop: 12 }}>
                The provider reports {dispatch?.state?.toLowerCase()}. The recorded payment is
                unchanged — corrections happen from the settled-payment record, not by retrying this
                dispatch.
              </Text>
            ) : null}
            <Divider style={{ margin: "14px 0" }} />
            <Kv
              label="Amount"
              value={
                <Text variant="strong" color="primary">
                  {intent.total} {intent.currency}
                </Text>
              }
            />
            <Kv label="Beneficiary" value={`${intent.beneficiary_id.slice(0, 8)}…`} />
            <Kv label="Value date" value={intent.value_date} />
            <Kv label="Provider" value={dispatch?.provider ?? "—"} />
            <Kv label="Provider reference" value={dispatch?.provider_ref ?? "Not issued yet"} />
            <Kv label="Submissions" value={String(dispatch?.submission_attempts ?? 0)} />
            <Kv
              label="Effect"
              value={dispatch?.effect_id?.slice(0, 12) ?? intent.effect_id?.slice(0, 12) ?? "—"}
            />
          </>
        )}
      </Card>

      {intent ? (
        <Card style={{ marginTop: 12 }}>
          <Text variant="label" color="primary" style={{ display: "block", marginBottom: 8 }}>
            Pays
          </Text>
          {parseTargets(intent.targets).map((t) => (
            <RecordRow
              key={t.open_item_id}
              icon="document"
              title={`Open item ${t.open_item_id.slice(0, 8)}…`}
              trailingTop={
                <Text variant="strong" color="primary">
                  {t.amount} {intent.currency}
                </Text>
              }
            />
          ))}
        </Card>
      ) : null}
    </div>
  );
}
