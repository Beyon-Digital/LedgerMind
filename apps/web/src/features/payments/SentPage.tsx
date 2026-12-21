//! screen.payment-sent (workspace: provider-accepted-not-settled) —
//! "Sent, awaiting bank".
//!
//! Polls `settlements/get_intent` + until
//! the payment is recorded in a terminal state — the payment screen only
//! renders what the wire actually reports. SETTLED hands off to
//! screen.payment-settled; FAILED/REFUNDED/CHARGEBACK render verbatim.
//!
//! Route: `/app/money/payments/sent?intent=<id>`.

import { useQuery } from "@tanstack/react-query";
import { EmptyState, Kv, PageHeader, RecordRow, Text } from "@finops/ui";
import { Button, CompletionHero, SectionTitle } from "@finops/ui/primitives";

import { navigate } from "../../lib/router";
import { workspaceKeys } from "../../lib/query";
import { CompletionSkeleton } from "../common/CompletionSkeleton";
import { Card, ErrorState } from "../common/States";
import {
  getPaymentIntent,
  intentStage,
  lifecycleLabel,
  parseTargets,
} from "./paymentsLib";
import { formatAmount } from "@finops/api-client";

function params(): URLSearchParams {
  return new URLSearchParams(window.location.search);
}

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

  if (!intentId) {
    return (
      <div className="lm-page">
        <PageHeader title="Sent, awaiting bank" />
        <Card>
          <EmptyState
            icon="payments"
            title="No payment selected"
            action={
              <Button size="compact" onClick={() => navigate("/app/tools/payments")}>
                Open payments
              </Button>
            }
          />
        </Card>
      </div>
    );
  }

  const intent = intentQ.data;
  const stage = intentStage(intent?.lifecycle);

  if (intentQ.error) {
    return (
      <div className="lm-page">
        <PageHeader title="Sent, awaiting bank" />
        <ErrorState
          error={intentQ.error}
          onRetry={() => {
            intentQ.refetch();
          }}
        />
      </div>
    );
  }

  const paymentId = intent?.payment_id ?? null;
  const settled = stage === "released" && !!paymentId;

  if (!intent) {
    return (
      <div className="lm-page">
        <CompletionSkeleton cards={1} />
      </div>
    );
  }

  const title = settled ? "Payment recorded" : "Sent, awaiting bank";
  const detail = `Released ${intent.value_date} via ${intent.connector.toLowerCase()}`;
  const next =
    settled && paymentId ? (
      <Button
        variant="primary"
        onClick={() => navigate(`/app/money/payments/settled?intent=${intentId}`)}
      >
        View settled payment
      </Button>
    ) : (
      <Button variant="primary" onClick={() => navigate("/app/tools/payments")}>
        Open payments
      </Button>
    );

  return (
    <div className="lm-page">
      <CompletionHero as="h1" title={title} detail={detail} primary={next} />

      <Card style={{ marginTop: 8 }}>
        <Kv label="Status" value={lifecycleLabel(intent.lifecycle)} />
        <Kv
          label="Amount"
          value={
            <Text variant="strong" color="primary">
              {formatAmount(intent.total, intent.currency)}
            </Text>
          }
        />
        <Kv label="Beneficiary" value={`${intent.beneficiary_id.slice(0, 8)}…`} />
        <Kv label="Value date" value={intent.value_date} />
        <Kv label="Effect" value={intent.effect_id?.slice(0, 12) ?? "—"} />
      </Card>

      <Card style={{ marginTop: 12 }}>
        <SectionTitle icon="money-out" className="mb-2">
          Pays
        </SectionTitle>
        {parseTargets(intent.targets).map((t) => (
          <RecordRow
            key={t.open_item_id}
            icon="document"
            title={`Open item ${t.open_item_id.slice(0, 8)}…`}
            trailingTop={
              <Text variant="strong" color="primary">
                {formatAmount(t.amount, intent.currency)}
              </Text>
            }
          />
        ))}
      </Card>
    </div>
  );
}
