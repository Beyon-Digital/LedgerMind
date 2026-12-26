//! screen.payment-sent — where one payment stands, and where it goes next.
//!
//! Says only what the server reports: recorded, waiting for a payment run, in a
//! bank file, paid. Nothing here says it was sent.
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
import {
  billName,
  paidTo,
  useBankAccountWords,
  useBillNumbers,
  useVendorNames,
} from "../paying/names";
import { getPaymentIntent, intentStage, parseTargets, type PaymentIntent } from "./paymentsLib";
import { nextStep, paidHow, referenceLabel, stateWords, wayOf } from "../paying/paymentWords";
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
    // Just recorded, it may still read as approved. A file payment waits for days.
    refetchInterval: (q) => {
      const now = q.state.data as PaymentIntent | null | undefined;
      return now?.lifecycle === "APPROVED" && wayOf(now.connector) === "self" ? 3000 : false;
    },
    staleTime: 0,
  });

  const intent = intentQ.data;
  const vendor = useVendorNames([intent?.party_id]).get(intent?.party_id ?? "");
  const payee = useBankAccountWords(intent?.party_id, intent?.beneficiary_id);
  const account = intent?.paid_by ? null : payee;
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

  if (!intent) {
    return (
      <div className="lm-page">
        <CompletionSkeleton cards={1} />
      </div>
    );
  }

  const way = wayOf(intent.connector);
  const state = stateWords(intent.lifecycle, way);
  const step = nextStep(intent);
  const done = intentStage(intent.lifecycle) === "released";
  const detail = [vendor, formatDate(intent.value_date, { dateStyle: "medium" })]
    .filter(Boolean)
    .join(" · ");
  const next = (
    <Button variant="primary" onClick={() => navigate(step.href)}>
      {step.label}
    </Button>
  );

  return (
    <div className="lm-page">
      {done ? (
        <CompletionHero
          as="h1"
          title={intent.lifecycle === "PAID" ? "Payment made" : "Payment recorded"}
          detail={detail}
          primary={next}
        />
      ) : (
        <>
          <PageHeader title={paidTo(vendor)} subtitle={state} />
          <Card>
            {step.words ? (
              <Text variant="body" color="secondary" style={{ display: "block", marginBottom: 12 }}>
                {step.words}
              </Text>
            ) : null}
            {next}
          </Card>
        </>
      )}

      <Card style={{ marginTop: 8 }}>
        <Kv label="How it’s paid" value={paidHow(intent)} />
        {intent.paid_reference ? (
          <Kv label={referenceLabel(intent.paid_by)} value={intent.paid_reference} />
        ) : null}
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
