//! Purchases → Bills: the standard list. The payables record adds the vendor's
//! own invoice number and flags a possible duplicate, and says which screen a
//! bill opens: duplicate, approved, or review.

import { useQuery } from "@tanstack/react-query";
import { FilePlus, Upload } from "@finops/ui/icons";
import { buttonVariants } from "@finops/ui/primitives";

import { HeaderAction } from "../../app/HeaderAction";
import { Link, navigate } from "../../lib/router";
import { stale, workspaceKeys } from "../../lib/query";
import { shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { DocumentList } from "../lists/DocumentList";
import { DiscardDraft } from "../money-in/DraftInvoices";
import { moneyOutReads, type Bill } from "./api";

const NEW_BILL = "/app/money/bills/new";
/** Pages of payables records read for those two facts; older rows go without. */
const RECORD_PAGES = 10;

async function billRecords(): Promise<Map<string, Bill>> {
  const records = new Map<string, Bill>();
  let cursor: string | undefined;
  for (let page = 0; page < RECORD_PAGES; page++) {
    const result = await moneyOutReads.listBills({ cursor, limit: 50 });
    for (const bill of result.items ?? []) records.set(bill.bill_id, bill);
    if (!result.next_cursor) break;
    cursor = result.next_cursor;
  }
  return records;
}

export function BillsPage(): React.JSX.Element {
  const tenant = useActiveTenant();
  const records = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "money-out", "bill-records"],
    staleTime: stale.feed,
    queryFn: billRecords,
  });
  return (
    <DocumentList
      kind="BILL"
      title="Bills"
      noun="bills"
      icon="receipt"
      actions={
        <>
          <HeaderAction icon={Upload} label="Add a bill document" href="/app/money/documents/new" />
          <HeaderAction
            icon={FilePlus}
            label="New bill"
            primary
            onClick={() => navigate(NEW_BILL)}
          />
        </>
      }
      emptyMessage="No bills yet."
      emptyAction={
        <Link
          href={NEW_BILL}
          data-slot="button"
          className={buttonVariants({ variant: "secondary" })}
        >
          New bill
        </Link>
      }
      row={(entry, base) => {
        const record = entry.bill_id ? records.data?.get(entry.bill_id) : undefined;
        const suspect = record?.duplicate_state === "SUSPECT";
        const posted = record
          ? record.lifecycle === "POSTED"
          : entry.status === "ISSUED" && entry.display_status !== "VOID";
        const page = entry.bill_id ? `/app/money/bills/${entry.bill_id}` : null;
        return {
          ...base,
          meta: record
            ? `${record.vendor_reference} · ${
                entry.due_date
                  ? `Due ${shortDate(entry.due_date)}`
                  : shortDate(record.vendor_invoice_date)
              }`
            : base.meta,
          badge: suspect ? { label: "Possible duplicate", tone: "danger" } : base.badge,
          href: page
            ? suspect
              ? `${page}/duplicate`
              : posted
                ? `${page}/approved`
                : page
            : undefined,
          // A draft that never became a bill can only be removed.
          action: !page && entry.status === "DRAFT" ? <DiscardDraft row={entry} /> : undefined,
        };
      }}
    />
  );
}
