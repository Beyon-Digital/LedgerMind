//! What a person can do to an order from its page: submit it, approve or reject
//! it, and cancel it. Cancelling is terminal, so it asks first in a dialog that
//! names the order and says what cannot be undone; only that dialog's final
//! button is filled danger (design spec: Button). Every command carries an
//! idempotency key that is kept when the outcome is unknown, so trying again
//! records it once.

import { useRef, useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import {
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  Field,
  InlineError,
  Textarea,
} from "@finops/ui/primitives";

import { isOutcomeUnknown } from "../inventory/errors";
import { newAttemptKey } from "../suite/api";
import { orderRefusal } from "./errors";
import { cancelConsequence, orderName } from "./orderModel";
import {
  cancelPurchaseOrder,
  decidePurchaseOrder,
  purchaseKeys,
  submitPurchaseOrder,
  type PurchaseOrderRow,
} from "./purchasesApi";

const REASON_MAX = 200;

/** One order command with its attempt key and its refusal sentence. */
export function useOrderCommand(
  prefix: string,
  run: (key: string) => Promise<void>,
  fallback: string,
): { start: () => void; pending: boolean; error: string | null } {
  const client = useQueryClient();
  const key = useRef(newAttemptKey(prefix));
  const [error, setError] = useState<string | null>(null);
  const mutation = useMutation({
    mutationFn: () => run(key.current),
    onSuccess: async () => {
      key.current = newAttemptKey(prefix);
      await client.invalidateQueries({ queryKey: purchaseKeys.root() });
    },
    onError: (reason) => {
      if (!isOutcomeUnknown(reason)) key.current = newAttemptKey(prefix);
      setError(orderRefusal(reason, fallback));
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

/** Submit (or submit again) for approval. */
export function useSubmitOrder(poId: string) {
  return useOrderCommand(
    "po-submit",
    (key) => submitPurchaseOrder(poId, key),
    "The order could not be submitted. Try again.",
  );
}

/** Approve a submitted order. */
export function useApproveOrder(poId: string) {
  return useOrderCommand(
    "po-approve",
    (key) => decidePurchaseOrder({ po_id: poId, decision: "APPROVE", reason: null }, key),
    "The order could not be approved. Try again.",
  );
}

interface DialogProps {
  order: Pick<PurchaseOrderRow, "po_id" | "po_ref" | "vendor_name" | "lifecycle">;
  open: boolean;
  onOpenChange: (open: boolean) => void;
}

export function CancelOrderDialog({ order, open, onOpenChange }: DialogProps): React.JSX.Element {
  const client = useQueryClient();
  const [error, setError] = useState<string | null>(null);
  const key = useRef(newAttemptKey("po-cancel"));
  const name = orderName(order);

  const confirm = useMutation({
    mutationFn: () => cancelPurchaseOrder(order.po_id, key.current),
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: purchaseKeys.root() });
      onOpenChange(false);
    },
    onError: (reason) => {
      if (!isOutcomeUnknown(reason)) key.current = newAttemptKey("po-cancel");
      setError(orderRefusal(reason, "The order could not be cancelled. Try again."));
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
          title={`Cancel ${name}?`}
          description="You cannot undo this."
          footer={
            <>
              <DialogClose asChild>
                <Button variant="secondary" disabled={confirm.isPending}>
                  Keep order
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
                {confirm.isPending ? "Cancelling…" : "Cancel order"}
              </Button>
            </>
          }
        >
          <p className="m-0 text-sm text-text-2">{cancelConsequence(order.lifecycle)}</p>
          {error ? <InlineError message={error} /> : null}
        </DialogContent>
      ) : null}
    </Dialog>
  );
}

export function RejectOrderDialog({ order, open, onOpenChange }: DialogProps): React.JSX.Element {
  const client = useQueryClient();
  const [reason, setReason] = useState("");
  const [error, setError] = useState<string | null>(null);
  const key = useRef(newAttemptKey("po-reject"));
  const name = orderName(order);

  const reject = useMutation({
    mutationFn: () =>
      decidePurchaseOrder(
        { po_id: order.po_id, decision: "REJECT", reason: reason.trim() || null },
        key.current,
      ),
    onSuccess: async () => {
      await client.invalidateQueries({ queryKey: purchaseKeys.root() });
      onOpenChange(false);
    },
    onError: (failure) => {
      if (!isOutcomeUnknown(failure)) key.current = newAttemptKey("po-reject");
      setError(orderRefusal(failure, "The order could not be rejected. Try again."));
    },
  });

  return (
    <Dialog
      open={open}
      onOpenChange={(next) => (reject.isPending ? undefined : onOpenChange(next))}
    >
      {open ? (
        <DialogContent
          size="sm"
          title={`Reject ${name}?`}
          description="It can be submitted again, or you can create a new order."
          footer={
            <>
              <DialogClose asChild>
                <Button variant="secondary" disabled={reject.isPending}>
                  Keep waiting
                </Button>
              </DialogClose>
              <Button
                variant="primary"
                disabled={reject.isPending}
                onClick={() => {
                  setError(null);
                  reject.mutate();
                }}
              >
                {reject.isPending ? "Rejecting…" : "Reject order"}
              </Button>
            </>
          }
        >
          <Field label="Reason" help="Optional. It is recorded with the decision.">
            {(c) => (
              <Textarea
                {...c}
                value={reason}
                maxLength={REASON_MAX}
                rows={3}
                disabled={reject.isPending}
                onChange={(e) => setReason(e.target.value)}
              />
            )}
          </Field>
          {error ? <InlineError message={error} /> : null}
        </DialogContent>
      ) : null}
    </Dialog>
  );
}
