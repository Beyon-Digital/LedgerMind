//! `screen.invoice` + `screen.invoice-part-paid` — one invoice detail
//! surface whose state derives from the issued header + its open item
//! (draft / issued-unpaid / part-paid / paid / voided). Payment history
//! comes from `list_allocations_for_item` — authoritative, never summed.

import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { FileCheck, Receipt, Send } from "@finops/ui/icons";

import { PageHeader } from "@finops/ui";
import { Button } from "@finops/ui/primitives";

import { useCopilotRecord } from "../../app/copilot-context";
import { HeaderAction } from "../../app/HeaderAction";
import { useViewport } from "../../app/viewport";
import { navigate, replace } from "../../lib/router";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, shortDate } from "../../lib/ui-hooks";
import { PortalFiles } from "../india/PortalFiles";
import { IssuedTax } from "../suite/IssuedTax";
import { InvoiceDeliveryPanel } from "../sales/InvoiceDelivery";
import { IssuedCredit } from "../india/IssuedCredit";
import {
  getDocumentHeader,
  getOpenItemDetailByHeader,
  getSchedule,
  listCommercialContacts,
  listDocumentLines,
} from "./api";
import { InvoiceChangeDialog } from "./InvoiceChangeDialog";
import { documentPath, documentWords } from "./kinds";
import { documentRef, invoiceScreenState } from "./model";
import { PrintInvoiceButton } from "./PrintInvoiceButton";
import {
  DocumentLines,
  Facts,
  LaneLoading,
  LoadFailed,
  Money,
  PAGE,
  partyName,
  SectionCard,
  StatusPill,
} from "./shared";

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
  const party = documentWords(headerQuery.data?.kind).party;
  const contactsQuery = useQuery({
    queryKey:
      party === "CUSTOMER"
        ? workspaceKeys.moneyCustomers(tenant)
        : [...workspaceKeys.contacts(tenant), "document-vendors"],
    staleTime: stale.accounts,
    enabled: headerQuery.data != null,
    queryFn: ({ signal }) => listCommercialContacts(party, { signal }),
  });
  // "New credit note" arrives here asking for the credit choice.
  const [creditAsked] = useState(() => {
    const asked = new URLSearchParams(window.location.search).get("change") === "credit";
    if (asked) replace(window.location.pathname);
    return asked;
  });

  const { compact } = useViewport();
  // Copilot can be asked about this invoice once it has loaded (requirement 7.3).
  useCopilotRecord(
    headerQuery.data && documentWords(headerQuery.data.kind).noun === "invoice"
      ? { kind: "invoice", id: headerId, label: documentRef(headerQuery.data) }
      : null,
  );

  if (headerQuery.isLoading) {
    return (
      <div className={PAGE}>
        <PageHeader title="Invoice" />
        <LaneLoading />
      </div>
    );
  }
  const header = headerQuery.data;
  if (headerQuery.isError || !header) {
    return (
      <div className={PAGE}>
        <PageHeader title="Invoice" />
        <LoadFailed
          what="this record"
          error={headerQuery.error ? queryError(headerQuery.error) : "It doesn’t exist."}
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
  const words = documentWords(header.kind);
  const isInvoice = words.noun === "invoice";
  const badge =
    !isInvoice && isIssued ? { label: "Issued", tone: "neutral" as const } : STATE_TONE[state];
  /** The one thing to do with it now. */
  const next =
    state === "draft"
      ? {
          icon: FileCheck,
          label: "Review & issue",
          go: () => navigate(documentPath(header.kind, headerId, "review")),
        }
      : (state === "issued-unpaid" || state === "part-paid") && item
        ? {
            icon: Receipt,
            label: "Receive payment",
            go: () => navigate(`/app/money/receipts/new/${item.open_item_id}`),
          }
        : null;
  const allocations = (itemQuery.data?.allocations ?? []).filter((a) => a.kind === "APPLY");

  return (
    <div className={`${PAGE} lm-print-area`}>
      <PageHeader
        title={documentRef(header)}
        subtitle={`${partyName(contactsQuery.data, header.party_id)} · ${header.currency}`}
        actions={
          <>
            {compact ? null : <StatusPill label={badge.label} tone={badge.tone} />}
            {next && !compact ? (
              <HeaderAction icon={next.icon} label={next.label} primary onClick={next.go} />
            ) : null}
            {isIssued ? (
              <>
                {words.party === "CUSTOMER" ? (
                  <HeaderAction
                    icon={Send}
                    label="Send"
                    href={`/app/money/invoices/${encodeURIComponent(headerId)}/send`}
                  />
                ) : null}
                {compact ? null : <PrintInvoiceButton inHeader />}
                {isInvoice ? (
                  <InvoiceChangeDialog
                    tenant={tenant}
                    header={header}
                    initial={creditAsked ? "credit" : undefined}
                  />
                ) : null}
              </>
            ) : null}
          </>
        }
      />

      {/* A phone's header has room for the title and little else. */}
      {compact ? (
        <div className="flex flex-wrap items-center justify-between gap-2">
          <StatusPill label={badge.label} tone={badge.tone} />
          {next ? (
            <Button variant="primary" className="lm-no-print" onClick={next.go}>
              {next.label}
            </Button>
          ) : null}
        </div>
      ) : null}

      <div className="grid grid-cols-1 items-start gap-4 lg:grid-cols-2">
        <SectionCard icon="receipt" title={words.title}>
          <Facts
            items={[
              [`${words.title} number`, header.document_number ?? header.temporary_ref],
              [
                words.party === "VENDOR" ? "Vendor" : "Customer",
                partyName(contactsQuery.data, header.party_id),
              ],
              ["Issued", header.issue_date ? shortDate(header.issue_date) : "—"],
              ["Due", header.due_date ? shortDate(header.due_date) : "On receipt"],
              ["Net", <Money amount={header.net_total} currency={header.currency} />],
              ["Tax", <Money amount={header.tax_total} currency={header.currency} />],
              [
                "Total",
                <Money amount={header.gross_total} currency={header.currency} variant="heading" />,
              ],
              header.memo && ["Memo", header.memo],
            ]}
          />
        </SectionCard>

        <div className="flex min-w-0 flex-col gap-4">
          {item ? (
            <SectionCard icon="wallet" title="Payment status">
              <Facts
                items={[
                  [
                    "Original amount",
                    <Money amount={item.original_amount} currency={item.currency} />,
                  ],
                  ["Received", <Money amount={item.allocated_total} currency={item.currency} />],
                  [
                    "Still owed",
                    <Money amount={item.open_amount} currency={item.currency} variant="heading" />,
                  ],
                  scheduleQuery.data && [
                    "Schedule",
                    `${shortDate(scheduleQuery.data.due_date)} · ${scheduleQuery.data.state}`,
                  ],
                  item.promised_date && ["Customer promised", shortDate(item.promised_date)],
                ]}
              />
            </SectionCard>
          ) : header.status === "ISSUED" && isInvoice ? (
            itemQuery.isError ? (
              <LoadFailed
                what="the payment status"
                error={queryError(itemQuery.error)}
                onRetry={() => void itemQuery.refetch()}
              />
            ) : (
              <p role="status" className="m-0 text-sm text-text-2">
                {itemQuery.isLoading ? "Loading…" : "Nothing due yet"}
              </p>
            )
          ) : null}

          {allocations.length ? (
            <SectionCard icon="money-in" title="Payments received">
              <ul className="m-0 flex list-none flex-col p-0">
                {allocations.map((a) => (
                  <li
                    key={a.allocation_id}
                    className="flex items-center justify-between gap-3 border-t border-border py-2 text-sm first:border-t-0"
                  >
                    <span className="text-text-2">{shortDate(a.accounting_date)}</span>
                    <Money amount={a.amount} currency={a.currency} />
                  </li>
                ))}
              </ul>
            </SectionCard>
          ) : null}
        </div>
      </div>

      <SectionCard icon="tasks" title="Lines">
        <DocumentLines
          lines={linesQuery.data ?? []}
          currency={header.currency}
          loading={linesQuery.isLoading}
          error={linesQuery.isError ? queryError(linesQuery.error) : null}
          onRetry={() => void linesQuery.refetch()}
          tax
        />
      </SectionCard>
      {header.kind === "DEBIT_NOTE" && header.status !== "DRAFT" ? (
        <IssuedCredit headerId={header.header_id} />
      ) : null}

      {isIssued ? (
        <>
          <IssuedTax headerId={headerId} currency={header.currency} />
          <PortalFiles
            headerId={headerId}
            kind={header.kind}
            number={header.document_number ?? header.temporary_ref}
          />
        </>
      ) : null}

      {isIssued ? (
        <div className="lm-no-print flex flex-col gap-4">
          {compact ? (
            <div>
              <PrintInvoiceButton />
            </div>
          ) : null}
          <InvoiceDeliveryPanel headerId={headerId} />
        </div>
      ) : null}
    </div>
  );
}
