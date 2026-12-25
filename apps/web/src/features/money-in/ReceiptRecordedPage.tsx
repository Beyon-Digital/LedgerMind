//! `screen.receipt-recorded` — post-receipt confirmation ("recorded, not
//! sent" state): the settlement read back from `get_settlement` — declared
//! vs allocated vs residual, each allocation leg to its invoice. A recorded
//! receipt can be reversed here; "Match bank transfer" routes to Banking.

import { useQuery } from "@tanstack/react-query";

import { PageHeader } from "@finops/ui";
import { Button, CompletionHero, InlineError } from "@finops/ui/primitives";

import { CompletionSkeleton } from "../common/CompletionSkeleton";
import { navigate } from "../../lib/router";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate } from "../../lib/ui-hooks";
import { getSettlementDetail, listCommercialContacts } from "./api";
import { getPaymentBySettlement } from "./invoice-changes";
import { isZeroMoney } from "./model";
import { ReverseReceiptDialog } from "./ReverseReceiptDialog";
import { Facts, LoadFailed, Money, PAGE, partyName, SectionCard } from "./shared";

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
      <div className={PAGE}>
        <CompletionSkeleton />
      </div>
    );
  }
  const detail = detailQuery.data;
  if (detailQuery.isError || !detail) {
    return (
      <div className={PAGE}>
        <PageHeader title="Payment received" />
        <LoadFailed
          what="this payment"
          error={detailQuery.error ? queryError(detailQuery.error) : "It doesn’t exist."}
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
    <div className={PAGE}>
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
        <Facts
          items={[
            ["Reference", settlement.source_ref],
            [
              "Applied to invoices",
              <Money amount={settlement.allocated_total} currency={settlement.currency} />,
            ],
            !isZeroMoney(settlement.residual) && [
              "Unapplied",
              <Money amount={settlement.residual} currency={settlement.currency} />,
            ],
          ]}
        />
      </SectionCard>

      {applied.length ? (
        <SectionCard icon="link" title="Applied to">
          <ul className="m-0 flex list-none flex-col p-0">
            {applied.map((a) => (
              <li
                key={a.allocation_id}
                className="flex items-center justify-between gap-3 border-t border-border py-2 text-sm first:border-t-0"
              >
                <span className="text-text-2">
                  Invoice allocation · {shortDate(a.accounting_date)}
                </span>
                <Money amount={a.amount} currency={a.currency} />
              </li>
            ))}
          </ul>
        </SectionCard>
      ) : null}

      <div className="flex flex-wrap gap-2">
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
