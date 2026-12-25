//! Sales → Credit notes. A credit note is raised against the invoice it
//! corrects, so "New" asks which invoice and opens that invoice's own dialog.

import { useState } from "react";
import { Plus } from "@finops/ui/icons";
import {
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  EntityPicker,
  Field,
  type PickerItem,
} from "@finops/ui/primitives";

import { HeaderAction } from "../../app/HeaderAction";
import { useNewParam } from "../../lib/new-param";
import { navigate } from "../../lib/router";
import { DiscardDraft } from "../money-in/DraftInvoices";
import { documentPath } from "../money-in/kinds";
import { listWithStatus } from "./api";
import { usePortalFileActions } from "../india/PortalFiles";
import { useDiscardDrafts } from "./documentActions";
import { DocumentList, STATUS_WORDS } from "./DocumentList";

/** Only an issued invoice can be credited. */
async function creditable(q: string, signal: AbortSignal): Promise<PickerItem[]> {
  const page = await listWithStatus({ kind: "INVOICE", q: q || undefined, limit: 50 }, { signal });
  return page.items
    .filter((row) => row.status === "ISSUED")
    .map((row) => ({
      id: row.header_id,
      label: `${row.document_number ?? row.temporary_ref} · ${row.party_name ?? ""}`,
      detail: STATUS_WORDS[row.display_status],
    }));
}

export function CreditNotesPage(): React.JSX.Element {
  const discard = useDiscardDrafts();
  // Goods that come back travel on the buyer's own e-way bill.
  const files = usePortalFileActions().filter((action) => action.id === "e-invoice-file");
  const [choosing, setChoosing] = useState(false);
  useNewParam(() => setChoosing(true));
  const choose = () => setChoosing(true);
  return (
    <>
      <DocumentList
        kind="CREDIT_NOTE"
        bulk={[...files, discard]}
        title="Credit notes"
        icon="document"
        actions={<HeaderAction icon={Plus} label="New credit note" primary onClick={choose} />}
        emptyMessage="No credit notes yet."
        emptyAction={<Button onClick={choose}>New credit note</Button>}
        row={(entry, base) => ({
          ...base,
          href: documentPath("CREDIT_NOTE", entry.header_id),
          action: entry.status === "DRAFT" ? <DiscardDraft row={entry} /> : undefined,
        })}
      />
      <Dialog open={choosing} onOpenChange={setChoosing}>
        <DialogContent
          title="New credit note"
          size="sm"
          footer={
            <DialogClose asChild>
              <Button>Cancel</Button>
            </DialogClose>
          }
        >
          <Field label="Invoice to credit">
            {(control) => (
              <EntityPicker<PickerItem>
                {...control}
                value={null}
                onChange={(invoice) => {
                  if (!invoice) return;
                  setChoosing(false);
                  navigate(`/app/money/invoices/${invoice.id}?change=credit`);
                }}
                search={creditable}
                placeholder="Choose an invoice"
                searchPlaceholder="Search invoices"
                emptyText="No issued invoices"
              />
            )}
          </Field>
        </DialogContent>
      </Dialog>
    </>
  );
}
