//! Sales → Quotes. A quote is made with the invoice form and posts nothing.

import { Plus } from "@finops/ui/icons";
import { buttonVariants } from "@finops/ui/primitives";

import { HeaderAction } from "../../app/HeaderAction";
import { useNewParam } from "../../lib/new-param";
import { Link, navigate } from "../../lib/router";
import { DiscardDraft } from "../money-in/DraftInvoices";
import { documentPath } from "../money-in/kinds";
import { useDiscardDrafts } from "./documentActions";
import { DocumentList } from "./DocumentList";

const NEW_QUOTE = "/app/sales/quotes/new";

export function QuotesPage(): React.JSX.Element {
  const discard = useDiscardDrafts();
  // Back from the form lands on this list.
  useNewParam(() => navigate(NEW_QUOTE));
  return (
    <DocumentList
      kind="QUOTE"
      bulk={[discard]}
      title="Quotes"
      icon="document"
      actions={
        <HeaderAction icon={Plus} label="New quote" primary onClick={() => navigate(NEW_QUOTE)} />
      }
      emptyMessage="No quotes yet."
      emptyAction={
        <Link
          href={NEW_QUOTE}
          data-slot="button"
          className={buttonVariants({ variant: "secondary" })}
        >
          New quote
        </Link>
      }
      row={(entry, base) => ({
        ...base,
        href: documentPath("QUOTE", entry.header_id, entry.status === "DRAFT" ? "edit" : undefined),
        action: entry.status === "DRAFT" ? <DiscardDraft row={entry} /> : undefined,
      })}
    />
  );
}
