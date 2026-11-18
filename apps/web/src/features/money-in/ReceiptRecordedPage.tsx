//! `screen.receipt-recorded` — post-receipt confirmation ("recorded, not
//! sent" state): the settlement read back from `get_settlement` — declared
//! vs allocated vs residual, each allocation leg to its invoice. A recorded
//! receipt can be reversed here; "Match bank transfer" routes to Banking.

import { useQuery } from "@tanstack/react-query";

import { Button, DataCard, ErrorState, PageHeader, Surface, Text } from "@finops/ui";
import { Button as ActionButton, InlineError } from "@finops/ui/primitives";

import { navigate } from "../../lib/router";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate } from "../../lib/ui-hooks";
import { getSettlementDetail, listCommercialContacts } from "./api";
import { getPaymentBySettlement } from "./invoice-changes";
import { isZeroMoney } from "./model";
import { ReverseReceiptDialog } from "./ReverseReceiptDialog";
import { LaneLoading, LaneNotice, Money, partyName, StatusPill } from "./shared";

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
        <PageHeader title="Receipt recorded" />
        <LaneLoading label="Reading back the settlement…" />
      </div>
    );
  }
  const detail = detailQuery.data;
  if (detailQuery.isError || !detail) {
    return (
      <div className="lm-page">
        <PageHeader title="Receipt recorded" />
        <ErrorState
          title="Couldn't confirm the receipt"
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
      <PageHeader
        title={`Receipt ${settlement.source_ref} ${reversed ? "reversed" : "recorded"}`}
        subtitle={`${shortDate(settlement.accounting_date)} · ${partyName(contactsQuery.data, settlement.party_id)}`}
        actions={
          <StatusPill
            label={reversed ? "Reversed" : "Recorded"}
            tone={reversed ? "neutral" : "success"}
          />
        }
      />

      <DataCard title="Settlement">
        <div className="lm-facts">
          <div>
            <div className="lm-fact-label">Reference</div>
            <div className="lm-fact-value">{settlement.source_ref}</div>
          </div>
          <div>
            <div className="lm-fact-label">Received</div>
            <div className="lm-fact-value">
              <Money
                amount={settlement.declared_total}
                currency={settlement.currency}
                variant="heading"
              />
            </div>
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
      </DataCard>

      {applied.length ? (
        <DataCard title="Applied to">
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
        </DataCard>
      ) : null}

      <Surface tone="secondary" radius="md" style={{ padding: "12px 14px" }}>
        <Text variant="small" color="secondary">
          {reversed
            ? "This receipt has been reversed. The invoices it paid are owed again."
            : "The receipt is booked and applied. Nothing is sent to the customer, and the bank feed match happens separately in Banking."}
        </Text>
      </Surface>

      <LaneNotice tone="accent">
        Bank matching lives in the Banking workspace —{" "}
        <button type="button" className="fu-link" onClick={() => navigate("/app/banking")}>
          open Banking to match this transfer
        </button>
        .
      </LaneNotice>

      <div style={{ display: "flex", gap: 10, flexWrap: "wrap" }}>
        <Button icon="check" onClick={() => navigate("/app/money/incoming")}>
          Done
        </Button>
        <Button
          variant="secondary"
          icon="receipt"
          onClick={() => navigate("/app/money/receipts/new")}
        >
          Record another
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
          message="Couldn’t check whether this receipt can be reversed."
          action={
            <ActionButton size="compact" onClick={() => void paymentQuery.refetch()}>
              Try again
            </ActionButton>
          }
        />
      ) : null}
    </div>
  );
}
