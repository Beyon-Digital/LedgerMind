//! `screen.invoice` + `screen.invoice-part-paid` — one invoice detail
//! surface whose state derives from the issued header + its open item
//! (draft / issued-unpaid / part-paid / paid / voided). Payment history
//! comes from `list_allocations_for_item` — authoritative, never summed.

import { useQuery } from "@tanstack/react-query";
import { FileCheck, Receipt } from "lucide-react";

import { DataCard, ErrorState, PageHeader, Text } from "@finops/ui";

import { useCopilotRecord } from "../../app/copilot-context";
import { HeaderAction } from "../../app/HeaderAction";
import { useViewport } from "../../app/viewport";
import { navigate } from "../../lib/router";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate } from "../../lib/ui-hooks";
import { InvoiceDeliveryPanel } from "../sales/InvoiceDelivery";
import {
  getDocumentHeader,
  getOpenItemDetailByHeader,
  getSchedule,
  listCommercialContacts,
  listDocumentLines,
} from "./api";
import { InvoiceChangeDialog } from "./InvoiceChangeDialog";
import { documentRef, invoiceScreenState } from "./model";
import { PrintInvoiceButton } from "./PrintInvoiceButton";
import { LaneLoading, LaneNotice, Money, partyName, StatusPill } from "./shared";

const STATE_TONE = {
  draft: { label: "Draft", tone: "neutral" as const },
  "issued-unpaid": { label: "Awaiting payment", tone: "accent" as const },
  "part-paid": { label: "Part paid", tone: "warning" as const },
  paid: { label: "Paid", tone: "success" as const },
  voided: { label: "Voided", tone: "danger" as const },
  other: { label: "Invoice", tone: "neutral" as const },
};

export function InvoiceDetailPage({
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
    queryFn: ({ signal }) => getOpenItemDetailByHeader(headerId, { signal }),
  });
  const scheduleQuery = useQuery({
    queryKey: [...workspaceKeys.moneyDocument(headerId, tenant), "schedule"],
    staleTime: stale.feed,
    enabled: headerQuery.data?.status === "ISSUED",
    queryFn: ({ signal }) => getSchedule(headerId, { signal }),
  });
  const contactsQuery = useQuery({
    queryKey: workspaceKeys.moneyCustomers(tenant),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listCommercialContacts("CUSTOMER", { signal }),
  });

  const { compact } = useViewport();
  // Copilot can be asked about this invoice once it has loaded (requirement 7.3).
  useCopilotRecord(
    headerQuery.data
      ? { kind: "invoice", id: headerId, label: documentRef(headerQuery.data) }
      : null,
  );

  if (headerQuery.isLoading) {
    return (
      <div className="lm-page">
        <PageHeader title="Invoice" />
        <LaneLoading />
      </div>
    );
  }
  const header = headerQuery.data;
  if (headerQuery.isError || !header) {
    return (
      <div className="lm-page">
        <PageHeader title="Invoice" />
        <ErrorState
          title="Invoice unavailable"
          body={headerQuery.error ? queryError(headerQuery.error) : "This invoice doesn't exist."}
          onRetry={() => void headerQuery.refetch()}
        />
      </div>
    );
  }

  const item = itemQuery.data?.item ?? null;
  // The backend's void status is "VOID"; the shared model only knows "VOIDED".
  const isVoid = header.status === "VOID" || header.status === "VOIDED";
  const isIssued = header.status === "ISSUED";
  const state = invoiceScreenState(isVoid ? { status: "VOIDED" } : header, item);
  const badge = STATE_TONE[state];
  const allocations = (itemQuery.data?.allocations ?? []).filter((a) => a.kind === "APPLY");

  return (
    <div className="lm-page lm-print-area">
      <PageHeader
        title={documentRef(header)}
        subtitle={`${partyName(contactsQuery.data, header.party_id)} · ${header.currency}`}
        actions={
          <>
            {compact ? null : <StatusPill label={badge.label} tone={badge.tone} />}
            {state === "draft" ? (
              <HeaderAction
                icon={FileCheck}
                label="Review & issue"
                primary
                onClick={() => navigate(`/app/money/invoices/${headerId}/review`)}
              />
            ) : null}
            {(state === "issued-unpaid" || state === "part-paid") && item ? (
              <HeaderAction
                icon={Receipt}
                label="Record payment"
                primary
                onClick={() => navigate(`/app/money/receipts/new/${item.open_item_id}`)}
              />
            ) : null}
            {isIssued ? (
              <>
                <PrintInvoiceButton inHeader />
                <InvoiceChangeDialog tenant={tenant} header={header} />
              </>
            ) : null}
          </>
        }
      />

      {/* A phone's header has no room for the status beside the actions. */}
      {compact ? (
        <div>
          <StatusPill label={badge.label} tone={badge.tone} />
        </div>
      ) : null}

      <div className="lm-grid-2">
        <DataCard title="Invoice">
          <div className="lm-facts">
            <div>
              <div className="lm-fact-label">Invoice number</div>
              <div className="lm-fact-value">{header.document_number ?? header.temporary_ref}</div>
            </div>
            <div>
              <div className="lm-fact-label">Customer</div>
              <div className="lm-fact-value">{partyName(contactsQuery.data, header.party_id)}</div>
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
              <div className="lm-fact-label">Net</div>
              <div className="lm-fact-value">
                <Money amount={header.net_total} currency={header.currency} />
              </div>
            </div>
            <div>
              <div className="lm-fact-label">Tax</div>
              <div className="lm-fact-value">
                <Money amount={header.tax_total} currency={header.currency} />
              </div>
            </div>
            <div>
              <div className="lm-fact-label">Total</div>
              <div className="lm-fact-value">
                <Money amount={header.gross_total} currency={header.currency} variant="heading" />
              </div>
            </div>
            {header.memo ? (
              <div>
                <div className="lm-fact-label">Memo</div>
                <div className="lm-fact-value">{header.memo}</div>
              </div>
            ) : null}
          </div>
        </DataCard>

        <div style={{ display: "flex", flexDirection: "column", gap: 20 }}>
          {item ? (
            <DataCard title="Payment status">
              <div className="lm-facts">
                <div>
                  <div className="lm-fact-label">Original amount</div>
                  <div className="lm-fact-value">
                    <Money amount={item.original_amount} currency={item.currency} />
                  </div>
                </div>
                <div>
                  <div className="lm-fact-label">Received</div>
                  <div className="lm-fact-value">
                    <Money amount={item.allocated_total} currency={item.currency} />
                  </div>
                </div>
                <div>
                  <div className="lm-fact-label">Still owed</div>
                  <div className="lm-fact-value">
                    <Money amount={item.open_amount} currency={item.currency} variant="heading" />
                  </div>
                </div>
                {scheduleQuery.data ? (
                  <div>
                    <div className="lm-fact-label">Schedule</div>
                    <div className="lm-fact-value">
                      {shortDate(scheduleQuery.data.due_date)} · {scheduleQuery.data.state}
                    </div>
                  </div>
                ) : null}
                {item.promised_date ? (
                  <div>
                    <div className="lm-fact-label">Customer promised</div>
                    <div className="lm-fact-value">{shortDate(item.promised_date)}</div>
                  </div>
                ) : null}
              </div>
            </DataCard>
          ) : header.status === "ISSUED" ? (
            <LaneNotice tone="warning">
              {itemQuery.isLoading
                ? "Loading…"
                : itemQuery.isError
                  ? `Payment status unavailable — ${queryError(itemQuery.error)}`
                  : "No receivable yet"}
            </LaneNotice>
          ) : null}

          {allocations.length ? (
            <DataCard title="Payments received">
              {allocations.map((a) => (
                <div
                  key={a.allocation_id}
                  style={{
                    display: "flex",
                    justifyContent: "space-between",
                    alignItems: "center",
                    padding: "8px 0",
                    borderBottom: "1px solid var(--lm-border-default)",
                  }}
                >
                  <Text variant="small" color="secondary">
                    {shortDate(a.accounting_date)}
                  </Text>
                  <Money amount={a.amount} currency={a.currency} />
                </div>
              ))}
            </DataCard>
          ) : null}
        </div>
      </div>

      <DataCard title="Lines" loading={linesQuery.isLoading}>
        <table className="lm-lines">
          <thead>
            <tr>
              <th>Description</th>
              <th className="lm-lines-num">Qty</th>
              <th className="lm-lines-num">Unit price</th>
              <th className="lm-lines-num">Net</th>
              <th className="lm-lines-num">Tax</th>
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
                  <Money amount={line.net_amount} currency={header.currency} variant="body" />
                </td>
                <td className="lm-lines-num">
                  <Money amount={line.tax_amount} currency={header.currency} variant="body" />
                </td>
                <td className="lm-lines-num">
                  <Money amount={line.gross_amount} currency={header.currency} variant="body" />
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </DataCard>

      {isIssued ? (
        <div className="lm-no-print">
          <InvoiceDeliveryPanel headerId={headerId} />
        </div>
      ) : null}
    </div>
  );
}
