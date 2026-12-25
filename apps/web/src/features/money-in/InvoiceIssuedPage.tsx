//! `screen.invoice-issued` — post-issue confirmation ("issued / delivery
//! queued" state): the authoritative number + receivable state, read back
//! from `get_header` + `get_open_item_by_header` (never from the command
//! promise alone). "Issue and send" is NOT collect-cash nor send-email.

import { useQuery } from "@tanstack/react-query";

import { PageHeader } from "@finops/ui";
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
import { DocumentLines, Facts, LoadFailed, Money, PAGE, partyName, SectionCard } from "./shared";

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
      <div className={PAGE}>
        <CompletionSkeleton />
      </div>
    );
  }
  const header = headerQuery.data;
  if (headerQuery.isError || !header) {
    return (
      <div className={PAGE}>
        <PageHeader title="Invoice issued" />
        <LoadFailed
          what="this record"
          error={headerQuery.error ? queryError(headerQuery.error) : "It doesn’t exist."}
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
    <div className={`${PAGE} lm-print-area`}>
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
        <Facts
          items={[
            ["Customer", partyName(contactsQuery.data, header.party_id)],
            [`${words.title} number`, header.document_number ?? "—"],
            ["Issued", header.issue_date ? shortDate(header.issue_date) : "—"],
            ["Due", header.due_date ? shortDate(header.due_date) : "On receipt"],
            [
              invoice ? "Amount due" : "Total",
              <Money
                amount={item?.open_amount ?? header.gross_total}
                currency={header.currency}
                variant="title"
              />,
            ],
          ]}
        />
      </SectionCard>

      <SectionCard icon="tasks" title="Lines">
        <DocumentLines
          lines={linesQuery.data ?? []}
          currency={header.currency}
          loading={linesQuery.isLoading}
          error={linesQuery.isError ? queryError(linesQuery.error) : null}
          onRetry={() => void linesQuery.refetch()}
        />
      </SectionCard>

      {item == null && issued && invoice ? (
        <p role="status" className="m-0 text-sm text-text-2">
          Payment details not ready yet.
        </p>
      ) : null}

      {issued ? (
        <div className="lm-no-print">
          <PrintInvoiceButton />
        </div>
      ) : null}
    </div>
  );
}
