//! Sales → Invoices: the standard list. A draft reopens in the editor and can
//! be discarded; an invoice awaiting money offers "Receive payment".

import { Plus, Receipt } from "@finops/ui/icons";
import { buttonVariants } from "@finops/ui/primitives";

import { HeaderAction } from "../../app/HeaderAction";
import { Link, navigate } from "../../lib/router";
import { useDiscardDrafts, useIssueInvoices } from "../lists/documentActions";
import { usePortalFileActions } from "../india/PortalFiles";
import { DocumentList, isOpenStatus } from "../lists/DocumentList";
import { DiscardDraft, draftEditPath } from "./DraftInvoices";

const NEW_INVOICE = "/app/money/invoices/new";

export function IncomingPage(): React.JSX.Element {
  const issue = useIssueInvoices();
  const discard = useDiscardDrafts();
  const files = usePortalFileActions();
  return (
    <DocumentList
      kind="INVOICE"
      bulk={[issue, ...files, discard]}
      title="Invoices"
      icon="receipt"
      actions={
        <>
          <HeaderAction icon={Receipt} label="Receive payment" href="/app/money/receipts/new" />
          <HeaderAction
            icon={Plus}
            label="New invoice"
            primary
            onClick={() => navigate(NEW_INVOICE)}
          />
        </>
      }
      emptyMessage="No invoices yet."
      emptyAction={
        <Link
          href={NEW_INVOICE}
          data-slot="button"
          className={buttonVariants({ variant: "secondary" })}
        >
          New invoice
        </Link>
      }
      row={(entry, base) => {
        const draft = entry.status === "DRAFT";
        return {
          ...base,
          href: draft ? draftEditPath(entry.header_id) : `/app/money/invoices/${entry.header_id}`,
          action: draft ? (
            <DiscardDraft row={entry} />
          ) : isOpenStatus(entry.display_status) ? (
            <Link
              href={`/app/money/receipts/new?invoice=${encodeURIComponent(entry.header_id)}`}
              data-slot="button"
              className={buttonVariants({ variant: "ghost", size: "compact" })}
              aria-label={`Receive payment for ${entry.document_number ?? entry.temporary_ref}`}
            >
              Receive payment
            </Link>
          ) : undefined,
        };
      }}
    />
  );
}
