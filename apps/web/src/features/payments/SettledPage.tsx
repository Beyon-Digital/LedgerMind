//! screen.payment-settled (workspace: settled) — "Bank confirms payment".
//!
//! Reads the recorded payment (`settlements/get_payment`), its dispatch and
//! the allocation events the settlement wrote — the authoritative evidence.
//! Route: `/app/money/payments/settled?intent=<id>` (or `?payment=<id>`).

import { useQuery } from "@tanstack/react-query";
import { EmptyState, Kv, PageHeader, RecordRow, Text } from "@finops/ui";
import { Button, CompletionHero, SectionTitle } from "@finops/ui/primitives";

import { navigate } from "../../lib/router";
import { stale, workspaceKeys } from "../../lib/query";
import { CompletionSkeleton } from "../common/CompletionSkeleton";
import { Card, ErrorState } from "../common/States";
import {
  getDispatchByIntent,
  getPaymentIntent,
  getPaymentRecord,
  listSettlementAllocations,
} from "./paymentsLib";
import { formatAmount } from "@finops/api-client";

function params(): URLSearchParams {
  return new URLSearchParams(window.location.search);
}

export function PaymentSettledPage(): React.JSX.Element {
  const p = params();
  const intentId = p.get("intent");
  const paymentParam = p.get("payment");

  const intentQ = useQuery({
    queryKey: workspaceKeys.paymentIntent(intentId ?? ""),
    queryFn: ({ signal }) => getPaymentIntent(intentId!, { signal }),
    enabled: !!intentId,
    staleTime: stale.feed,
  });
  const paymentId = paymentParam ?? intentQ.data?.payment_id ?? null;
  const paymentQ = useQuery({
    queryKey: workspaceKeys.paymentRecord(paymentId ?? ""),
    queryFn: ({ signal }) => getPaymentRecord(paymentId!, { signal }),
    enabled: !!paymentId,
    staleTime: stale.feed,
  });
  const dispatchQ = useQuery({
    queryKey: workspaceKeys.paymentDispatch(intentId ?? ""),
    queryFn: ({ signal }) => getDispatchByIntent(intentId!, null, { signal }),
    enabled: !!intentId,
    staleTime: stale.feed,
  });
  const settlementId = paymentQ.data?.settlement_id ?? null;
  const allocationsQ = useQuery({
    queryKey: [...workspaceKeys.tenant(), "allocations", settlementId ?? ""],
    queryFn: ({ signal }) => listSettlementAllocations(settlementId!, { signal }),
    enabled: !!settlementId,
    staleTime: stale.feed,
  });

  if (!intentId && !paymentParam) {
    return (
      <div className="lm-page">
        <PageHeader title="Bank confirms payment" />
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

  const payment = paymentQ.data;
  const error = intentQ.error ?? paymentQ.error ?? dispatchQ.error ?? allocationsQ.error;
  if (error) {
    return (
      <div className="lm-page">
        <PageHeader title="Bank confirms payment" />
        <ErrorState
          error={error}
          onRetry={() => {
            intentQ.refetch();
            paymentQ.refetch();
            dispatchQ.refetch();
            allocationsQ.refetch();
          }}
        />
      </div>
    );
  }

  const allocations = allocationsQ.data?.items ?? [];

  if (!payment) {
    return (
      <div className="lm-page">
        <CompletionSkeleton cards={1} />
      </div>
    );
  }

  const reversed = payment.lifecycle === "REVERSED";
  const openPayments = (
    <Button variant="primary" onClick={() => navigate("/app/tools/payments")}>
      Open payments
    </Button>
  );

  return (
    <div className="lm-page">
      {reversed ? (
        <>
          <PageHeader
            title="Payment reversed"
            subtitle={formatAmount(payment.amount, payment.currency)}
          />
          <div>{openPayments}</div>
        </>
      ) : (
        <CompletionHero
          as="h1"
          title="Bank confirms payment"
          detail={`Posted ${payment.accounting_date}`}
          amount={formatAmount(payment.amount, payment.currency)}
          primary={openPayments}
        />
      )}
      <Card style={{ marginTop: 8 }}>
        <Kv
          label="Payment"
          value={
            <Text variant="small" color="primary">
              {payment.payment_id}
            </Text>
          }
        />
        <Kv label="Settlement" value={payment.settlement_id ?? "—"} />
        <Kv
          label="Provider reference"
          value={dispatchQ.data?.provider_ref ?? payment.provider_ref ?? "—"}
        />
        <Kv label="Channel" value={payment.channel} />
        <Kv label="Accounting date" value={payment.accounting_date} />
        <Kv label="Journal" value={payment.journal_id ?? "—"} />
        {payment.unapplied_amount ? (
          <Kv label="Unapplied" value={formatAmount(payment.unapplied_amount, payment.currency)} />
        ) : null}
      </Card>

      {allocations.length ? (
        <Card style={{ marginTop: 12 }}>
          <SectionTitle icon="check" className="mb-2">
            What it settled
          </SectionTitle>
          {allocations.map((a) => (
            <RecordRow
              key={a.allocation_id}
              icon="document"
              title={`Open item ${a.open_item_id.slice(0, 8)}…`}
              subtitle={`${a.kind.toLowerCase()} · ${a.accounting_date}`}
              trailingTop={
                <Text variant="strong" color="primary">
                  {formatAmount(a.amount, a.currency)}
                </Text>
              }
            />
          ))}
        </Card>
      ) : null}
    </div>
  );
}
