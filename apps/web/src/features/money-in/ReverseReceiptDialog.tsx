//! "Reverse this receipt" — books the compensating entry for a recorded
//! receipt (`corrections.payment.reverse`). The reason is optional; the
//! accounting date defaults to today. Denied and closed-period answers show
//! inline and keep the dialog open; only a SUCCEEDED receipt counts.

import { useMutation, useQueryClient } from "@tanstack/react-query";
import * as React from "react";

import {
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  DialogTrigger,
  Field,
  InlineError,
  Input,
  Textarea,
} from "@finops/ui/primitives";

import { invalidateMoneyInWrites } from "../../lib/query";
import { changeErrorMessage, reverseReceipt } from "./invoice-changes";
import { todayIsoDate } from "./model";

const REASON_MAX = 255;
const ISO_DATE = /^\d{4}-\d{2}-\d{2}$/;

export function ReverseReceiptDialog({
  tenant,
  receiptRef,
  paymentId,
  bookId,
}: {
  tenant: string;
  receiptRef: string;
  paymentId: string;
  bookId: string;
}): React.JSX.Element {
  const queryClient = useQueryClient();
  const [open, setOpen] = React.useState(false);
  const [reason, setReason] = React.useState("");
  const [date, setDate] = React.useState(() => todayIsoDate());
  const [touched, setTouched] = React.useState(false);
  const [failure, setFailure] = React.useState<string | null>(null);
  const [done, setDone] = React.useState(false);

  const trimmed = reason.trim();
  const reasonError =
    trimmed.length > REASON_MAX ? `Keep the reason to ${REASON_MAX} characters or fewer.` : null;
  const dateError = ISO_DATE.test(date) ? null : "Pick the date the reversal is booked.";

  const reverse = useMutation({
    mutationFn: () =>
      reverseReceipt({
        payment_id: paymentId,
        book_id: bookId,
        accounting_date: date,
        reason: trimmed || null,
      }),
    onSuccess: () => setDone(true),
    onError: (error) => setFailure(changeErrorMessage(error)),
  });

  const onOpenChange = (next: boolean) => {
    if (reverse.isPending) return;
    setOpen(next);
    if (next) {
      setReason("");
      setDate(todayIsoDate());
      setTouched(false);
      setFailure(null);
      setDone(false);
      reverse.reset();
    } else if (done) {
      void invalidateMoneyInWrites(queryClient, tenant);
    }
  };

  const submit = () => {
    setTouched(true);
    setFailure(null);
    if (reasonError || dateError) return;
    reverse.mutate();
  };

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogTrigger asChild>
        <Button>Reverse this receipt</Button>
      </DialogTrigger>
      <DialogContent
        title="Reverse this receipt"
        description={`Receipt ${receiptRef} was recorded in error or the money never arrived.`}
        footer={
          done ? (
            <DialogClose asChild>
              <Button>Close</Button>
            </DialogClose>
          ) : (
            <>
              <DialogClose asChild>
                <Button disabled={reverse.isPending}>Keep receipt</Button>
              </DialogClose>
              <Button variant="destructive-confirm" disabled={reverse.isPending} onClick={submit}>
                {reverse.isPending ? "Reversing" : "Reverse receipt"}
              </Button>
            </>
          )
        }
      >
        {done ? (
          <p role="status" className="text-base text-text">
            Receipt {receiptRef} is reversed. The invoices it paid are owed again.
          </p>
        ) : (
          <form
            className="flex flex-col gap-4"
            onSubmit={(event) => {
              event.preventDefault();
              submit();
            }}
          >
            <p className="text-sm text-text-2">
              Books an entry that undoes this receipt. The invoices it was applied to owe the money
              again.
            </p>
            <Field
              label="Reason"
              help={`Optional, ${REASON_MAX} characters at most. It is kept in the audit history.`}
              error={touched ? reasonError : null}
            >
              {(control) => (
                <Textarea
                  {...control}
                  value={reason}
                  disabled={reverse.isPending}
                  onChange={(e) => setReason(e.target.value)}
                />
              )}
            </Field>
            <Field
              label="Accounting date"
              required
              help="The date the reversal is booked."
              error={touched ? dateError : null}
            >
              {(control) => (
                <Input
                  {...control}
                  type="date"
                  value={date}
                  disabled={reverse.isPending}
                  onChange={(e) => setDate(e.target.value)}
                />
              )}
            </Field>
            {failure ? <InlineError message={failure} /> : null}
          </form>
        )}
      </DialogContent>
    </Dialog>
  );
}
