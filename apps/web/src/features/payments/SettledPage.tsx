//! screen.payment-settled (workspace: settled) — "Bank confirms payment".
//!
//! Reads the recorded payment (`settlements/get_payment`), its dispatch and
//! the allocation events the settlement wrote — the authoritative evidence.
//! Route: `/app/money/payments/settled?intent=<id>` (or `?payment=<id>`).

import { useQuery } from "@tanstack/react-query";
import { Badge, Button, Divider, Kv, PageHeader, RecordRow, Text } from "@finops/ui";

import { navigate } from "../../lib/router";
import { stale, workspaceKeys } from "../../lib/query";
import { Card, EmptyState as SharedEmpty, ErrorState } from "../common/States";
import {
  getDispatchByIntent,
  getPaymentIntent,
  getPaymentRecord,
  listSettlementAllocations,
} from "./paymentsLib";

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
          <SharedEmpty
            title="No payment selected"
            body="Open a settled payment from the payments list."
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

  return (
    <div className="lm-page">
      <PageHeader
        title="Bank confirms payment"
        subtitle={
          payment
            ? `Posted ${payment.accounting_date} · journal ${payment.journal_id?.slice(0, 8) ?? "—"}…`
            : undefined
        }
      />
      <Card style={{ marginTop: 8 }}>
        <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between" }}>
          <Text variant="heading" color="primary">
            {payment ? `${payment.amount} ${payment.currency}` : "Payment"}
          </Text>
          <Badge tone="success">{payment?.lifecycle === "REVERSED" ? "Reversed" : "Settled"}</Badge>
        </div>
        <Text variant="body" color="secondary" style={{ display: "block", marginTop: 6 }}>
          The bank settled this payment — this is the recorded result, not a new receipt.
        </Text>
        <Divider style={{ margin: "14px 0" }} />
        {payment ? (
          <>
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
              <Kv label="Unapplied" value={`${payment.unapplied_amount} ${payment.currency}`} />
            ) : null}
          </>
        ) : (
          <Kv label="Status" value="Loading payment record…" />
        )}
      </Card>

      {allocations.length ? (
        <Card style={{ marginTop: 12 }}>
          <Text variant="label" color="primary" style={{ display: "block", marginBottom: 8 }}>
            What it settled
          </Text>
          {allocations.map((a) => (
            <RecordRow
              key={a.allocation_id}
              icon="document"
              title={`Open item ${a.open_item_id.slice(0, 8)}…`}
              subtitle={`${a.kind.toLowerCase()} · ${a.accounting_date}`}
              trailingTop={
                <Text variant="strong" color="primary">
                  {a.amount} {a.currency}
                </Text>
              }
            />
          ))}
        </Card>
      ) : null}
    </div>
  );
}
