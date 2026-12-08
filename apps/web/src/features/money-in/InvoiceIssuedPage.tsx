//! `screen.invoice-issued` — post-issue confirmation ("issued / delivery
//! queued" state): the authoritative number + receivable state, read back
//! from `get_header` + `get_open_item_by_header` (never from the command
//! promise alone). "Issue and send" is NOT collect-cash nor send-email.

import { useQuery } from "@tanstack/react-query";

import { ErrorState, PageHeader, RowSkeleton } from "@finops/ui";
import { Button, CompletionHero } from "@finops/ui/primitives";

import { CompletionSkeleton } from "../common/CompletionSkeleton";
import { navigate } from "../../lib/router";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate } from "../../lib/ui-hooks";
import {
  getDocumentHeader,
  getOpenItemByHeader,
  listCommercialContacts,
  listDocumentLines,
} from "./api";
import { documentPath, documentWords } from "./kinds";
import { documentRef } from "./model";
import { PrintInvoiceButton } from "./PrintInvoiceButton";
import { LaneNotice, Money, partyName, SectionCard } from "./shared";

export function InvoiceIssuedPage({
  tenant,
  headerId,
}: {
  tenant: string;
  headerId: string;
}): React.JSX.Element {
  const headerQuery = useQuery({
    queryKey: [...workspaceKeys.moneyDocument(headerId, tenant), "header"],
    staleTime: stale.feed,
    queryFn: ({ signal }) => getDocumentHeader(headerId, { signal }),
  });
  const linesQuery = useQuery({
    queryKey: [...workspaceKeys.moneyDocument(headerId, tenant), "lines"],
    staleTime: stale.feed,
    enabled: headerQuery.data != null,
    queryFn: ({ signal }) => listDocumentLines(headerId, { signal }),
  });
  const itemQuery = useQuery({
    queryKey: [...workspaceKeys.moneyDocument(headerId, tenant), "open-item"],
    staleTime: stale.feed,
    enabled: headerQuery.data?.status === "ISSUED",
    queryFn: ({ signal }) => getOpenItemByHeader(headerId, { signal }),
  });
  const contactsQuery = useQuery({
    queryKey: workspaceKeys.moneyCustomers(tenant),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listCommercialContacts("CUSTOMER", { signal }),
  });

  if (headerQuery.isLoading) {
    return (
      <div className="lm-page">
        <CompletionSkeleton />
      </div>
    );
  }
  const header = headerQuery.data;
  if (headerQuery.isError || !header) {
    return (
      <div className="lm-page">
        <PageHeader title="Invoice issued" />
        <ErrorState
          title="Couldn't confirm the issue"
          body={headerQuery.error ? queryError(headerQuery.error) : "The invoice doesn't exist."}
          onRetry={() => void headerQuery.refetch()}
        />
      </div>
    );
  }

  const item = itemQuery.data;
  const issued = header.status === "ISSUED";
  const words = documentWords(header.kind);
  const invoice = words.noun === "invoice";

  return (
    <div className="lm-page lm-print-area">
      {issued ? (
        <CompletionHero
          as="h1"
          className="lm-no-print"
          title={`${words.title} ${documentRef(header)} issued`}
          detail={partyName(contactsQuery.data, header.party_id)}
          primary={
            <Button variant="primary" onClick={() => navigate(documentPath(header.kind, headerId))}>
              View {words.noun}
            </Button>
          }
          secondary={
            item ? (
              <Button
                variant="secondary"
                onClick={() => navigate(`/app/money/receipts/new/${item.open_item_id}`)}
              >
                Receive payment
              </Button>
            ) : undefined
          }
        />
      ) : (
        <>
          <PageHeader title={words.title} subtitle={header.status} />
          <div className="lm-no-print">
            <Button variant="primary" onClick={() => navigate(documentPath(header.kind, headerId))}>
              View {words.noun}
            </Button>
          </div>
        </>
      )}

      <SectionCard icon="money-in" title={invoice ? "What the customer owes" : words.title}>
        <div className="lm-facts">
          <div>
            <div className="lm-fact-label">Customer</div>
            <div className="lm-fact-value">{partyName(contactsQuery.data, header.party_id)}</div>
          </div>
          <div>
            <div className="lm-fact-label">{words.title} number</div>
            <div className="lm-fact-value">{header.document_number ?? "—"}</div>
          </div>
          <div>
            <div className="lm-fact-label">Issued</div>
            <div className="lm-fact-value">
              {header.issue_date ? shortDate(header.issue_date) : "—"}
            </div>
          </div>
          <div>
            <div className="lm-fact-label">Due</div>
            <div className="lm-fact-value">
              {header.due_date ? shortDate(header.due_date) : "On receipt"}
            </div>
          </div>
          <div>
            <div className="lm-fact-label">{invoice ? "Amount due" : "Total"}</div>
            <div className="lm-fact-value">
              <Money
                amount={item?.open_amount ?? header.gross_total}
                currency={header.currency}
                variant="title"
              />
            </div>
          </div>
        </div>
      </SectionCard>

      <SectionCard icon="tasks" title="Lines">
        {linesQuery.isLoading ? (
          Array.from({ length: 3 }, (_, i) => <RowSkeleton key={i} />)
        ) : (
          <table className="lm-lines">
            <thead>
              <tr>
                <th>Description</th>
                <th className="lm-lines-num">Qty</th>
                <th className="lm-lines-num">Unit price</th>
                <th className="lm-lines-num">Amount</th>
              </tr>
            </thead>
            <tbody>
              {(linesQuery.data ?? []).map((line) => (
                <tr key={line.line_id}>
                  <td>{line.description}</td>
                  <td className="lm-lines-num">{line.quantity}</td>
                  <td className="lm-lines-num">
                    <Money amount={line.unit_price} currency={header.currency} variant="body" />
                  </td>
                  <td className="lm-lines-num">
                    <Money amount={line.gross_amount} currency={header.currency} variant="body" />
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </SectionCard>

      {item == null && issued && invoice ? (
        <LaneNotice tone="warning">Payment details not ready yet.</LaneNotice>
      ) : null}

      {issued ? (
        <div className="lm-no-print">
          <PrintInvoiceButton />
        </div>
      ) : null}
    </div>
  );
}
