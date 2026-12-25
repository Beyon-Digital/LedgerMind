//! Purchases → Bills: the standard list. The payables record adds the vendor's
//! own invoice number and flags a possible duplicate, and says which screen a
//! bill opens: duplicate, approved, or review.

import { useQuery } from "@tanstack/react-query";
import { ApiError } from "@finops/api-client";
import { FilePlus, Upload } from "@finops/ui/icons";
import { buttonVariants } from "@finops/ui/primitives";

import { HeaderAction } from "../../app/HeaderAction";
import { Link, navigate } from "../../lib/router";
import { stale, workspaceKeys } from "../../lib/query";
import { usePrimaryBook } from "../../lib/finance";
import { useActiveTenant } from "../../lib/ui-hooks";
import { inWords, type BulkAction } from "../common/list";
import type { DocumentRow } from "../lists/api";
import { NO_BOOK, sendOne, useDiscardDrafts } from "../lists/documentActions";
import { DocumentList } from "../lists/DocumentList";
import { DiscardDraft } from "../money-in/DraftInvoices";
import { postRefusal } from "../purchases/matchErrors";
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
  const book = usePrimaryBook();
  const discard = useDiscardDrafts();
  const recordOf = (row: DocumentRow) => (row.bill_id ? records.data?.get(row.bill_id) : undefined);
  // Approving and posting are two steps with a person's check between them, so
  // each has its own button and neither runs the other.
  const approve: BulkAction<DocumentRow> = {
    id: "approve",
    label: "Approve",
    done: "approved",
    applies: (row) => recordOf(row)?.lifecycle === "SUBMITTED",
    run: (row, { attempt }) =>
      sendOne(
        "payables.bill.decide",
        { bill_id: row.bill_id!, decision: "APPROVE", reason: null },
        attempt,
      ),
  };
  const post: BulkAction<DocumentRow> = {
    id: "post",
    label: "Post",
    done: "posted",
    consequence: "Each posts to the books on its planned date.",
    applies: (row) => {
      const record = recordOf(row);
      return record?.lifecycle === "APPROVED" && record.planned_accounting_date != null;
    },
    run: async (row, { attempt }) => {
      const record = recordOf(row)!;
      const bookId = record.book_id ?? book.data;
      if (!bookId) throw new Error(NO_BOOK);
      try {
        return await sendOne(
          "payables.bill.post",
          {
            bill_id: record.bill_id,
            header_id: row.header_id,
            book_id: bookId,
            accounting_date: record.planned_accounting_date!,
            // Posting is gated by the document's version, which this list reads.
            expected_version: row.row_version,
          },
          attempt,
          bookId,
        );
      } catch (error) {
        // Its match to a purchase order can be what holds it.
        throw error instanceof ApiError ? error : new Error(postRefusal(error, inWords(error)));
      }
    },
  };
  return (
    <DocumentList
      kind="BILL"
      bulk={[approve, post, discard]}
      title="Bills"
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
        const record = recordOf(entry);
        const suspect = record?.duplicate_state === "SUSPECT";
        const posted = record
          ? record.lifecycle === "POSTED"
          : entry.status === "ISSUED" && entry.display_status !== "VOID";
        const page = entry.bill_id ? `/app/money/bills/${entry.bill_id}` : null;
        return {
          ...base,
          number: record?.vendor_reference ?? base.number,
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
