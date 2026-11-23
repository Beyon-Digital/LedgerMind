//! What a person can do to a sales order from its page: confirm it, draft an
//! invoice from what was delivered, and end it. Cancelling and closing are
//! terminal, so each asks first in a dialog that names the order and says what
//! cannot be undone; only that dialog's final button is filled danger (design
//! spec: Button). Every command carries an idempotency key that is kept when the
//! outcome is unknown, so trying again records it once.

import { useRef, useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Button, Dialog, DialogClose, DialogContent, InlineError } from "@finops/ui/primitives";

import { displayMoney } from "../../lib/finance";
import { isOutcomeUnknown } from "../inventory/errors";
import { newAttemptKey } from "../suite/api";
import { salesRefusal } from "./errors";
import {
  cancelSalesOrder,
  closeSalesOrder,
  confirmSalesOrder,
  draftInvoiceFromOrder,
  salesKeys,
  type ConfirmResult,
  type SalesLineRow,
  type SalesOrderRow,
} from "./salesApi";
import { cancelConsequence, closeConsequence, orderLabel, orderName } from "./salesModel";

type OrderRef = Pick<
  SalesOrderRow,
  "sales_order_id" | "order_number" | "order_ref" | "customer_name" | "lifecycle" | "row_version"
>;

/** One order command with its attempt key and its refusal sentence. */
function useSalesCommand<T>(
  prefix: string,
  run: (key: string) => Promise<T>,
  fallback: string,
  done: (result: T) => void,
): { start: () => void; pending: boolean; error: string | null } {
  const client = useQueryClient();
  const key = useRef(newAttemptKey(prefix));
  const [error, setError] = useState<string | null>(null);
  const mutation = useMutation({
    mutationFn: () => run(key.current),
    onSuccess: async (result) => {
      key.current = newAttemptKey(prefix);
      await client.invalidateQueries({ queryKey: salesKeys.root() });
      done(result);
    },
    onError: (reason) => {
      if (!isOutcomeUnknown(reason)) key.current = newAttemptKey(prefix);
      setError(salesRefusal(reason, fallback));
    },
  });
  return {
    start: () => {
      setError(null);
      mutation.mutate();
    },
    pending: mutation.isPending,
    error,
  };
}

/** The sentence after a confirm: the number, the reservations and, when the
 * customer's exposure passes their limit, a warning. A warning never stops the
 * order. */
export function confirmedSentence(result: ConfirmResult, order: OrderRef): string {
  const label = result.orderNumber ? `Order ${result.orderNumber}` : orderLabel(order);
  const parts = [`${label} is confirmed.`];
  if (result.reserved > 0) {
    parts.push(
      `Stock was reserved for ${result.reserved} ${result.reserved === 1 ? "line" : "lines"}.`,
    );
  }
  const warning = result.creditWarning;
  if (warning) {
    parts.push(
      `This customer now owes or has ordered ${displayMoney(warning.exposure)}, which is over their credit limit of ${displayMoney(warning.credit_limit)}.`,
    );
  }
  return parts.join(" ");
}

/** Confirm a draft. */
export function useConfirmOrder(order: OrderRef, onDone: (message: string) => void) {
  return useSalesCommand(
    "so-confirm",
    (key) =>
      confirmSalesOrder(
        { sales_order_id: order.sales_order_id, expected_version: order.row_version },
        key,
      ),
    "The order could not be confirmed. Nothing was changed.",
    (result) => onDone(confirmedSentence(result, order)),
  );
}

/** Draft one invoice for what was delivered and not yet invoiced. */
export function useDraftInvoice(orderId: string, onDrafted: (headerId: string) => void) {
  return useSalesCommand(
    "so-invoice",
    (key) => draftInvoiceFromOrder(orderId, key),
    "The invoice could not be drafted. Nothing was recorded.",
    (result) => onDrafted(result.header_id),
  );
}

interface DialogProps {
  order: OrderRef;
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onDone: (message: string) => void;
}

/** The shell both terminal actions share: a confirm dialog with a danger button
 * that is filled only here. */
function EndOrderDialog({
  open,
  onOpenChange,
  title,
  consequence,
  keepLabel,
  confirmLabel,
  pendingLabel,
  run,
  prefix,
  fallback,
  doneMessage,
  onDone,
}: Omit<DialogProps, "order"> & {
  title: string;
  consequence: string;
  keepLabel: string;
  confirmLabel: string;
  pendingLabel: string;
  run: (key: string) => Promise<void>;
  prefix: string;
  fallback: string;
  doneMessage: string;
}): React.JSX.Element {
  const client = useQueryClient();
  const [error, setError] = useState<string | null>(null);
  const key = useRef(newAttemptKey(prefix));

  const confirm = useMutation({
    mutationFn: () => run(key.current),
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: salesKeys.root() });
      onOpenChange(false);
      onDone(doneMessage);
    },
    onError: (reason) => {
      if (!isOutcomeUnknown(reason)) key.current = newAttemptKey(prefix);
      setError(salesRefusal(reason, fallback));
    },
  });

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => (confirm.isPending ? undefined : onOpenChange(next))}
    >
      {open ? (
        <DialogContent
          size="sm"
          title={title}
          description="You cannot undo this."
          footer={
            <>
              <DialogClose asChild>
                <Button variant="secondary" disabled={confirm.isPending}>
                  {keepLabel}
                </Button>
              </DialogClose>
              <Button
                variant="destructive-confirm"
                disabled={confirm.isPending}
                onClick={() => {
                  setError(null);
                  confirm.mutate();
                }}
              >
                {confirm.isPending ? pendingLabel : confirmLabel}
              </Button>
            </>
          }
        >
          <p className="m-0 text-sm text-text-2">{consequence}</p>
          {error ? <InlineError message={error} /> : null}
        </DialogContent>
      ) : null}
    </Dialog>
  );
}

export function CancelOrderDialog(props: DialogProps): React.JSX.Element {
  const { order } = props;
  const name = orderName(order);
  return (
    <EndOrderDialog
      {...props}
      title={`Cancel ${name}?`}
      consequence={cancelConsequence(order.lifecycle)}
      keepLabel="Keep order"
      confirmLabel="Cancel order"
      pendingLabel="Cancelling…"
      prefix="so-cancel"
      fallback="The order could not be cancelled. Nothing was changed."
      doneMessage={`${orderLabel(order)} was cancelled.`}
      run={(key) =>
        cancelSalesOrder(
          { sales_order_id: order.sales_order_id, expected_version: order.row_version },
          key,
        )
      }
    />
  );
}

export function CloseOrderDialog({
  lines,
  closeLabel,
  ...props
}: DialogProps & {
  lines: readonly SalesLineRow[];
  closeLabel: "Close short" | "Close order";
}): React.JSX.Element {
  const { order } = props;
  const name = orderName(order);
  return (
    <EndOrderDialog
      {...props}
      title={`${closeLabel} on ${name}?`}
      consequence={closeConsequence(order.lifecycle, lines)}
      keepLabel="Keep order open"
      confirmLabel={closeLabel}
      pendingLabel="Closing…"
      prefix="so-close"
      fallback="The order could not be closed. Nothing was changed."
      doneMessage={`${orderLabel(order)} was closed.`}
      run={(key) =>
        closeSalesOrder(
          { sales_order_id: order.sales_order_id, expected_version: order.row_version },
          key,
        )
      }
    />
  );
}
