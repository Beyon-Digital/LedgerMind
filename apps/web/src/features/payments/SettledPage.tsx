//! screen.payment-settled (workspace: settled) — "Payment recorded".
//!
//! Reads the recorded payment (`settlements/get_payment`) and the allocation
//! events the settlement wrote — the authoritative evidence. No bank has
//! confirmed anything, so the screen does not say one has.
//! Route: `/app/money/payments/settled?intent=<id>` (or `?payment=<id>`).

import { useQuery } from "@tanstack/react-query";
import { EmptyState, Kv, PageHeader, RecordRow, Text } from "@finops/ui";
import { Button, CompletionHero, SectionTitle } from "@finops/ui/primitives";

import { formatDate } from "../../lib/dates";
import { Link, navigate } from "../../lib/router";
import { stale, workspaceKeys } from "../../lib/query";
import { CompletionSkeleton } from "../common/CompletionSkeleton";
import { Card, ErrorState } from "../common/States";
import { billName, useBillNumbers, useVendorNames } from "../paying/names";
import { methodWords, referenceLabel } from "../paying/paymentWords";
import { getPaymentIntent, getPaymentRecord, listSettlementAllocations } from "./paymentsLib";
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
  const settlementId = paymentQ.data?.settlement_id ?? null;
  const allocationsQ = useQuery({
    queryKey: [...workspaceKeys.tenant(), "allocations", settlementId ?? ""],
    queryFn: ({ signal }) => listSettlementAllocations(settlementId!, { signal }),
    enabled: !!settlementId,
    staleTime: stale.feed,
  });

  const vendor = useVendorNames([paymentQ.data?.party_id]).get(paymentQ.data?.party_id ?? "");
  const bills = useBillNumbers(
    (allocationsQ.data?.items ?? []).map((allocation) => allocation.open_item_id),
    paymentQ.data?.book_id,
  );

  if (!intentId && !paymentParam) {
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

  const payment = paymentQ.data;
  const error = intentQ.error ?? paymentQ.error ?? allocationsQ.error;
  if (error) {
    return (
      <div className="lm-page">
        <PageHeader title="Payment" />
        <ErrorState
          error={error}
          onRetry={() => {
            intentQ.refetch();
            paymentQ.refetch();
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
  const how = methodWords(payment.method);
  // Without a bank the server writes a stand-in reference made of the id.
  const bankReference =
    payment.channel === "SANDBOX" || payment.provider_ref === payment.reference
      ? null
      : payment.provider_ref;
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
          title="Payment recorded"
          detail={[vendor, formatDate(payment.accounting_date, { dateStyle: "medium" })]
            .filter(Boolean)
            .join(" · ")}
          amount={formatAmount(payment.amount, payment.currency)}
          primary={openPayments}
        />
      )}
      <Card style={{ marginTop: 8 }}>
        {vendor ? <Kv label="Vendor" value={vendor} /> : null}
        <Kv
          label="Date"
          value={formatDate(payment.accounting_date, { dateStyle: "medium" }) ?? "—"}
        />
        {how ? <Kv label="How it was paid" value={how} /> : null}
        {payment.reference ? (
          <Kv label={referenceLabel(payment.method)} value={payment.reference} />
        ) : null}
        {bankReference ? <Kv label="Bank reference" value={bankReference} /> : null}
        {payment.journal_id ? (
          <Kv
            label="Journal entry"
            value={
              <Link href={`/app/tools/journal/${encodeURIComponent(payment.journal_id)}`}>
                View entry
              </Link>
            }
          />
        ) : null}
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
              title={billName(bills.get(a.open_item_id))}
              subtitle={[
                formatDate(a.accounting_date, { dateStyle: "medium" }),
                /revers/i.test(a.kind) ? "Reversed" : null,
              ]
                .filter(Boolean)
                .join(" · ")}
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
