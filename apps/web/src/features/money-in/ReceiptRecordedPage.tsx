//! `screen.receipt-recorded` — post-receipt confirmation ("recorded, not
//! sent" state): the settlement read back from `get_settlement` — declared
//! vs allocated vs residual, each allocation leg to its invoice. A recorded
//! receipt can be reversed here; "Match bank transfer" routes to Banking.

import { useQuery } from "@tanstack/react-query";

import { ErrorState, PageHeader, Text } from "@finops/ui";
import { Button, CompletionHero, InlineError } from "@finops/ui/primitives";

import { CompletionSkeleton } from "../common/CompletionSkeleton";
import { navigate } from "../../lib/router";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate } from "../../lib/ui-hooks";
import { getSettlementDetail, listCommercialContacts } from "./api";
import { getPaymentBySettlement } from "./invoice-changes";
import { isZeroMoney } from "./model";
import { ReverseReceiptDialog } from "./ReverseReceiptDialog";
import { Money, partyName, SectionCard } from "./shared";

export function ReceiptRecordedPage({
  tenant,
  settlementId,
}: {
  tenant: string;
  settlementId: string;
}): React.JSX.Element {
  const detailQuery = useQuery({
    queryKey: workspaceKeys.moneySettlement(settlementId, tenant),
    staleTime: stale.feed,
    queryFn: ({ signal }) => getSettlementDetail(settlementId, { signal }),
  });
  const contactsQuery = useQuery({
    queryKey: workspaceKeys.moneyCustomers(tenant),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listCommercialContacts("CUSTOMER", { signal }),
  });

  const paymentQuery = useQuery({
    queryKey: [...workspaceKeys.moneySettlement(settlementId, tenant), "payment"],
    staleTime: stale.feed,
    enabled: detailQuery.data != null,
    queryFn: ({ signal }) => getPaymentBySettlement(settlementId, { signal }),
  });

  if (detailQuery.isLoading) {
    return (
      <div className="lm-page">
        <CompletionSkeleton />
      </div>
    );
  }
  const detail = detailQuery.data;
  if (detailQuery.isError || !detail) {
    return (
      <div className="lm-page">
        <PageHeader title="Payment received" />
        <ErrorState
          title="Couldn't confirm the payment"
          body={detailQuery.error ? queryError(detailQuery.error) : "The settlement doesn't exist."}
          onRetry={() => void detailQuery.refetch()}
        />
      </div>
    );
  }

  const { settlement, allocations } = detail;
  const applied = allocations.filter((a) => a.kind === "APPLY");
  const payment = paymentQuery.data ?? null;
  const reversed = payment?.lifecycle === "REVERSED";
  const reverseBook = payment?.book_id ?? settlement.book_id;

  return (
    <div className="lm-page">
      {reversed ? (
        <PageHeader
          title={`Payment ${settlement.source_ref} reversed`}
          subtitle={`${shortDate(settlement.accounting_date)} · ${partyName(contactsQuery.data, settlement.party_id)}`}
        />
      ) : (
        <CompletionHero
          as="h1"
          title={`Payment ${settlement.source_ref} received`}
          detail={`${shortDate(settlement.accounting_date)} · ${partyName(contactsQuery.data, settlement.party_id)}`}
          amount={
            <Money
              amount={settlement.declared_total}
              currency={settlement.currency}
              variant="heading"
            />
          }
          primary={
            <Button variant="primary" onClick={() => navigate("/app/money/incoming")}>
              Done
            </Button>
          }
          secondary={
            <Button variant="secondary" onClick={() => navigate("/app/money/receipts/new")}>
              Record another
            </Button>
          }
        />
      )}

      <SectionCard icon="wallet" title="Settlement">
        <div className="lm-facts">
          <div>
            <div className="lm-fact-label">Reference</div>
            <div className="lm-fact-value">{settlement.source_ref}</div>
          </div>
          <div>
            <div className="lm-fact-label">Applied to invoices</div>
            <div className="lm-fact-value">
              <Money amount={settlement.allocated_total} currency={settlement.currency} />
            </div>
          </div>
          {!isZeroMoney(settlement.residual) ? (
            <div>
              <div className="lm-fact-label">Unapplied</div>
              <div className="lm-fact-value">
                <Money amount={settlement.residual} currency={settlement.currency} />
              </div>
            </div>
          ) : null}
        </div>
      </SectionCard>

      {applied.length ? (
        <SectionCard icon="link" title="Applied to">
          {applied.map((a) => (
            <div
              key={a.allocation_id}
              style={{
                display: "flex",
                justifyContent: "space-between",
                alignItems: "center",
                gap: 12,
                padding: "8px 0",
                borderBottom: "1px solid var(--lm-border-default)",
              }}
            >
              <Text variant="small" color="secondary">
                Invoice allocation · {shortDate(a.accounting_date)}
              </Text>
              <Money amount={a.amount} currency={a.currency} />
            </div>
          ))}
        </SectionCard>
      ) : null}

      <div style={{ display: "flex", gap: 10, flexWrap: "wrap" }}>
        {reversed ? (
          <Button variant="primary" onClick={() => navigate("/app/money/incoming")}>
            Done
          </Button>
        ) : null}
        <Button variant="ghost" onClick={() => navigate("/app/banking")}>
          Match bank transfer
        </Button>
        {payment && !reversed && payment.payment_id && reverseBook ? (
          <ReverseReceiptDialog
            tenant={tenant}
            receiptRef={settlement.source_ref}
            paymentId={payment.payment_id}
            bookId={reverseBook}
          />
        ) : null}
      </div>
      {paymentQuery.isError ? (
        <InlineError
          message="Couldn’t check whether this payment can be reversed."
          action={
            <Button size="compact" onClick={() => void paymentQuery.refetch()}>
              Try again
            </Button>
          }
        />
      ) : null}
    </div>
  );
}
