//! The facts of a bill, the same on every screen that shows one.

import React from "react";
import { formatMoney } from "@finops/api-client";
import { Kv } from "@finops/ui-native";

import type { Bill } from "../../lib/money-out";
import { shortDate } from "../../lib/ui-hooks";

export const LIFECYCLE_WORDS: Record<string, string> = {
  RECEIVED: "Received",
  SUBMITTED: "Waiting for approval",
  APPROVED: "Approved",
  POSTED: "Posted",
  REJECTED: "Rejected",
  CANCELLED: "Cancelled",
  DUPLICATE: "Duplicate",
};

export function BillFacts({
  bill,
  vendor,
  status = false,
}: {
  bill: Bill;
  vendor?: string;
  /** Say where the bill stands, on a screen that has no badge for it. */
  status?: boolean;
}): React.JSX.Element {
  return (
    <>
      {vendor ? <Kv label="Vendor" value={vendor} /> : null}
      <Kv label="Vendor reference" value={bill.vendor_reference} />
      <Kv label="Invoice date" value={shortDate(bill.vendor_invoice_date)} />
      {bill.planned_accounting_date ? (
        <Kv
          label="Accounting date"
          value={shortDate(bill.planned_accounting_date)}
        />
      ) : null}
      {status ? (
        <Kv
          label="Status"
          value={LIFECYCLE_WORDS[bill.lifecycle] ?? bill.lifecycle}
        />
      ) : null}
      <Kv
        label="Declared total"
        value={formatMoney(bill.declared_total, bill.currency)}
      />
    </>
  );
}
