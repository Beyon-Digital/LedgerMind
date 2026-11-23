//! "Bill from purchase order": choose an order with goods received and the bill
//! form is filled in from it, one line for each order line that is received and
//! not yet billed, at the order's price, with a reference to the order line. The
//! person then changes whatever differs from the vendor's invoice.

import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Button, EmptyState, Field, InlineError, Select, Skeleton } from "@finops/ui/primitives";

import { stale } from "../../lib/query";
import { queryError } from "../../lib/ui-hooks";
import { MovementDialog } from "../inventory/MovementParts";
import { fmtDate } from "../workbench/helpers";
import { listBillableOrders } from "./billFromOrder";
import { matchKeys } from "./matchApi";

export function BillFromOrderDialog({
  hasLines,
  onChoose,
  onOpenChange,
}: {
  /** The form already has lines, which choosing an order replaces. */
  hasLines: boolean;
  onChoose: (poId: string) => void;
  onOpenChange: (open: boolean) => void;
}): React.JSX.Element {
  const orders = useQuery({
    queryKey: [...matchKeys.root(), "billable-orders"],
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listBillableOrders({ signal }),
  });
  const [chosen, setChosen] = useState<string | null>(null);
  const [submitted, setSubmitted] = useState(false);
  const rows = orders.data ?? [];

  return (
    <MovementDialog
      title="Bill from purchase order"
      description={
        hasLines
          ? "Choose an order. The lines you entered are replaced by what was received and not yet billed."
          : "Choose an order. The bill is filled in with what was received and not yet billed."
      }
      formId="bill-from-order-form"
      submitLabel="Use this order"
      pending={false}
      pendingLabel="Loading…"
      submitDisabled={orders.isPending || rows.length === 0}
      onOpenChange={onOpenChange}
      error={null}
      onSubmit={() => {
        setSubmitted(true);
        if (!chosen) return;
        onChoose(chosen);
        onOpenChange(false);
      }}
    >
      {orders.isPending ? (
        <div role="status" aria-label="Loading the orders" className="flex flex-col gap-2">
          <Skeleton className="h-10 w-full" />
        </div>
      ) : orders.error ? (
        <InlineError
          message={queryError(orders.error)}
          action={
            <Button size="compact" onClick={() => void orders.refetch()}>
              Try again
            </Button>
          }
        />
      ) : rows.length === 0 ? (
        <EmptyState message="No order has goods received yet. Receive goods against an order first." />
      ) : (
        <Field
          label="Purchase order"
          required
          error={submitted && !chosen ? "Choose an order." : null}
        >
          {(c) => (
            <Select
              key={chosen ? "chosen" : "empty"}
              id={c.id}
              aria-describedby={c["aria-describedby"]}
              invalid={c.invalid}
              value={chosen}
              placeholder="Choose an order"
              onValueChange={setChosen}
              options={rows.map((order) => ({
                value: order.po_id,
                label: `${order.po_ref ? `Order ${order.po_ref}` : "Order"} · ${order.vendor_name ?? "Vendor"} · ${fmtDate(order.created_at)}`,
              }))}
            />
          )}
        </Field>
      )}
    </MovementDialog>
  );
}
