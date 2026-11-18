//! `screen.invoice-issued` — post-issue confirmation ("issued / delivery
//! queued" state): the authoritative number + receivable state, read back
//! from `get_header` + `get_open_item_by_header` (never from the command
//! promise alone). "Issue and send" is NOT collect-cash nor send-email.

import { useQuery } from "@tanstack/react-query";

import { Button, DataCard, ErrorState, PageHeader, Surface, Text } from "@finops/ui";

import { navigate } from "../../lib/router";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate } from "../../lib/ui-hooks";
import {
  getDocumentHeader,
  getOpenItemByHeader,
  listCommercialContacts,
  listDocumentLines,
} from "./api";
import { documentRef } from "./model";
import { PrintInvoiceButton } from "./PrintInvoiceButton";
import { LaneLoading, LaneNotice, Money, partyName, StatusPill } from "./shared";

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
        <PageHeader title="Invoice issued" />
        <LaneLoading label="Reading back the issued invoice…" />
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

  return (
    <div className="lm-page lm-print-area">
      <PageHeader
        title={issued ? `Invoice ${documentRef(header)} issued` : "Invoice"}
        subtitle={
          issued
            ? "The receivable is open — the customer owes the amount below."
            : "Still being finalized…"
        }
        actions={
          <StatusPill
            label={issued ? "Issued" : header.status}
            tone={issued ? "accent" : "neutral"}
          />
        }
      />

      <DataCard title="What the customer owes">
        <div className="lm-facts">
          <div>
            <div className="lm-fact-label">Customer</div>
            <div className="lm-fact-value">{partyName(contactsQuery.data, header.party_id)}</div>
          </div>
          <div>
            <div className="lm-fact-label">Invoice number</div>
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
            <div className="lm-fact-label">Amount due</div>
            <div className="lm-fact-value">
              <Money
                amount={item?.open_amount ?? header.gross_total}
                currency={header.currency}
                variant="title"
              />
            </div>
          </div>
        </div>
      </DataCard>

      <DataCard title="Lines" loading={linesQuery.isLoading}>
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
      </DataCard>

      <Surface
        tone="secondary"
        radius="md"
        className="lm-no-print"
        style={{ padding: "12px 14px" }}
      >
        <Text variant="small" color="secondary">
          Issuing does not email the customer. Print or save it as a PDF to send it yourself, and
          record the receipt from this invoice when the money arrives.
        </Text>
      </Surface>
      {item == null && issued ? (
        <LaneNotice tone="warning">
          The receivable hasn't materialized yet — refresh in a moment or open the invoice details.
        </LaneNotice>
      ) : null}

      <div className="lm-no-print" style={{ display: "flex", gap: 10, flexWrap: "wrap" }}>
        <Button icon="check" onClick={() => navigate(`/app/money/invoices/${headerId}`)}>
          View invoice
        </Button>
        {item ? (
          <Button
            variant="secondary"
            icon="receipt"
            onClick={() => navigate(`/app/money/receipts/new/${item.open_item_id}`)}
          >
            Record payment
          </Button>
        ) : null}
        {issued ? <PrintInvoiceButton /> : null}
        <Button variant="ghost" onClick={() => navigate("/app/money/incoming")}>
          Back to money in
        </Button>
      </div>
    </div>
  );
}
