import React from "react";

import { ListRow } from "@finops/ui-native";

import { shortDate } from "../../lib/ui-hooks";
import type { Bill } from "../../lib/money-out";

const LIFECYCLE_TONES: Record<
  string,
  "neutral" | "accent" | "success" | "warning" | "danger"
> = {
  RECEIVED: "neutral",
  SUBMITTED: "accent",
  APPROVED: "warning",
  POSTED: "success",
  REJECTED: "danger",
  CANCELLED: "neutral",
  DUPLICATE: "danger",
};

/** Shared bill row — same labelling the web RecordRow produces. */
export function BillRow({
  bill,
  onPress,
}: {
  bill: Bill;
  onPress?: () => void;
}) {
  return (
    <ListRow
      icon="receipt"
      title={bill.vendor_reference}
      subtitle={shortDate(bill.vendor_invoice_date)}
      amount={bill.declared_total}
      status={{
        label:
          bill.duplicate_state === "SUSPECT"
            ? "Possible duplicate"
            : bill.lifecycle.charAt(0) + bill.lifecycle.slice(1).toLowerCase(),
        tone:
          bill.duplicate_state === "SUSPECT"
            ? "warning"
            : (LIFECYCLE_TONES[bill.lifecycle] ?? "neutral"),
      }}
      onPress={onPress}
    />
  );
}
