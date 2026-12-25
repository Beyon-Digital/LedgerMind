//! screen.payment-sent — "Payment recorded".
//!
//! Reads `settlements/get_intent` until the payment is recorded, and says only
//! what the server reports: recorded or not yet. Nothing here says it was sent.
//!
//! Route: `/app/money/payments/sent?intent=<id>`.

import { useQuery } from "@tanstack/react-query";
import { EmptyState, Kv, PageHeader, RecordRow, Text } from "@finops/ui";
import { Button, CompletionHero, SectionTitle } from "@finops/ui/primitives";

import { formatDate } from "../../lib/dates";
import { navigate } from "../../lib/router";
import { workspaceKeys } from "../../lib/query";
import { CompletionSkeleton } from "../common/CompletionSkeleton";
import { Card, ErrorState } from "../common/States";
import { billName, useBankAccountWords, useBillNumbers, useVendorNames } from "../paying/names";
import { getPaymentIntent, intentStage, lifecycleLabel, parseTargets } from "./paymentsLib";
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
    // Keep it fresh until it is recorded.
    refetchInterval: (q) => {
      const stage = intentStage((q.state.data as { lifecycle?: string } | null)?.lifecycle);
      return stage === "released" ? false : 3000;
    },
    staleTime: 0,
  });

  const intent = intentQ.data;
  const vendor = useVendorNames([intent?.party_id]).get(intent?.party_id ?? "");
  const account = useBankAccountWords(intent?.party_id, intent?.beneficiary_id);
  const targets = parseTargets(intent?.targets);
  const bills = useBillNumbers(
    targets.map((target) => target.open_item_id),
    intent?.book_id,
  );

  if (!intentId) {
    return (
      <div className="lm-page">
        <PageHeader title="Payment" />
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

  const stage = intentStage(intent?.lifecycle);

  if (intentQ.error) {
    return (
      <div className="lm-page">
        <PageHeader title="Payment" />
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

  const title = settled ? "Payment recorded" : lifecycleLabel(intent.lifecycle);
  const detail = [vendor, formatDate(intent.value_date, { dateStyle: "medium" })]
    .filter(Boolean)
    .join(" · ");
  const next =
    settled && paymentId ? (
      <Button
        variant="primary"
        onClick={() => navigate(`/app/money/payments/settled?intent=${intentId}`)}
      >
        View payment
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
        {account ? <Kv label="Bank account" value={account} /> : null}
        <Kv label="Date" value={formatDate(intent.value_date, { dateStyle: "medium" }) ?? "—"} />
      </Card>

      <Card style={{ marginTop: 12 }}>
        <SectionTitle icon="money-out" className="mb-2">
          Bills
        </SectionTitle>
        {targets.map((t) => (
          <RecordRow
            key={t.open_item_id}
            icon="document"
            title={billName(bills.get(t.open_item_id))}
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
