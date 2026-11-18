//! "Change this invoice" — one dialog, three ways to undo or fix an issued
//! invoice: void it, issue a credit note, or cancel and replace. Each states
//! its accounting effect in one sentence and needs a reason. Only a SUCCEEDED
//! receipt counts; approval, closed-period and version-conflict answers show
//! inline in words and keep the dialog open.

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
import { navigate } from "../../lib/router";
import type { DocumentHeader } from "./api";
import {
  cancelAndReplaceInvoice,
  changeErrorMessage,
  creditInvoice,
  isVersionConflict,
  voidInvoice,
} from "./invoice-changes";
import { documentRef, todayIsoDate } from "./model";

export type InvoiceChangeKind = "void" | "credit" | "replace";

const CHOICES: { kind: InvoiceChangeKind; label: string; effect: string; confirm: string }[] = [
  {
    kind: "void",
    label: "Void it",
    effect: "Reverses the journal entry. The invoice number stays used.",
    confirm: "Void invoice",
  },
  {
    kind: "credit",
    label: "Issue a credit note",
    effect:
      "Credits the full amount back to the customer with a new credit note. The invoice stays on record.",
    confirm: "Issue credit note",
  },
  {
    kind: "replace",
    label: "Cancel and replace",
    effect:
      "Voids this invoice and issues a new one with the same lines. The new invoice gets its own number.",
    confirm: "Cancel and replace",
  },
];

const REASON_MAX = 255;
const ISO_DATE = /^\d{4}-\d{2}-\d{2}$/;

interface Done {
  message: string;
  href: string | null;
  hrefLabel: string | null;
}

export function InvoiceChangeDialog({
  tenant,
  header,
}: {
  tenant: string;
  header: DocumentHeader;
}): React.JSX.Element {
  const queryClient = useQueryClient();
  const [open, setOpen] = React.useState(false);
  const [kind, setKind] = React.useState<InvoiceChangeKind>("void");
  const [reason, setReason] = React.useState("");
  const [date, setDate] = React.useState(() => todayIsoDate());
  const [touched, setTouched] = React.useState(false);
  const [failure, setFailure] = React.useState<{ message: string; conflict: boolean } | null>(null);
  const [done, setDone] = React.useState<Done | null>(null);

  const target = {
    header_id: header.header_id,
    row_version: header.row_version,
    book_id: header.book_id,
  };
  const ref = documentRef(header);
  const choice = CHOICES.find((c) => c.kind === kind) ?? CHOICES[0]!;
  const trimmed = reason.trim();
  const reasonError =
    trimmed.length === 0
      ? "Say why you are changing this invoice."
      : trimmed.length > REASON_MAX
        ? `Keep the reason to ${REASON_MAX} characters or fewer.`
        : null;
  const dateError = ISO_DATE.test(date) ? null : "Pick the date this change takes effect.";

  const refresh = () => invalidateMoneyInWrites(queryClient, tenant);

  const change = useMutation({
    mutationFn: async (): Promise<Done | "replaced"> => {
      const input = { reason: trimmed, accounting_date: date };
      if (kind === "void") {
        await voidInvoice(target, input);
        return {
          message: `Invoice ${ref} is voided. Its journal entry has been reversed.`,
          href: null,
          hrefLabel: null,
        };
      }
      if (kind === "credit") {
        const out = await creditInvoice(target, input);
        return {
          message: `Credit note${out.document_number ? ` ${out.document_number}` : ""} issued for the full amount of invoice ${ref}.`,
          href: out.correction_header_id ? `/app/money/invoices/${out.correction_header_id}` : null,
          hrefLabel: "View credit note",
        };
      }
      const out = await cancelAndReplaceInvoice(target, input);
      if (out.replacement_header_id) {
        // The replacement is issued in the same command: open it, not an editor.
        await refresh();
        navigate(`/app/money/invoices/${out.replacement_header_id}`);
        return "replaced";
      }
      return {
        message: `Invoice ${ref} is voided and its replacement is issued.`,
        href: null,
        hrefLabel: null,
      };
    },
    onSuccess: (outcome) => {
      if (outcome === "replaced") {
        setOpen(false);
        return;
      }
      setDone(outcome);
    },
    onError: (error) =>
      setFailure({ message: changeErrorMessage(error), conflict: isVersionConflict(error) }),
  });

  const onOpenChange = (next: boolean) => {
    if (change.isPending) return;
    setOpen(next);
    if (next) {
      setKind("void");
      setReason("");
      setDate(todayIsoDate());
      setTouched(false);
      setFailure(null);
      setDone(null);
      change.reset();
    } else if (done) {
      void refresh();
    }
  };

  const submit = () => {
    setTouched(true);
    setFailure(null);
    if (reasonError || dateError) return;
    change.mutate();
  };

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogTrigger asChild>
        <Button>Change this invoice</Button>
      </DialogTrigger>
      <DialogContent
        title="Change this invoice"
        description={`Invoice ${ref} is issued, so it can’t be edited. Choose how to correct it.`}
        footer={
          done ? (
            <>
              <DialogClose asChild>
                <Button>Close</Button>
              </DialogClose>
              {done.href ? (
                <Button
                  onClick={() => {
                    setOpen(false);
                    void refresh();
                    navigate(done.href!);
                  }}
                >
                  {done.hrefLabel}
                </Button>
              ) : null}
            </>
          ) : (
            <>
              <DialogClose asChild>
                <Button disabled={change.isPending}>Keep invoice</Button>
              </DialogClose>
              <Button variant="destructive-confirm" disabled={change.isPending} onClick={submit}>
                {change.isPending ? "Working" : choice.confirm}
              </Button>
            </>
          )
        }
      >
        {done ? (
          <p role="status" className="text-base text-text">
            {done.message}
          </p>
        ) : (
          <form
            className="flex flex-col gap-4"
            onSubmit={(event) => {
              event.preventDefault();
              submit();
            }}
          >
            <fieldset className="flex flex-col gap-2" disabled={change.isPending}>
              <legend className="mb-2 text-sm font-medium text-text">
                What do you want to do?
              </legend>
              {CHOICES.map((c) => (
                <label
                  key={c.kind}
                  className="flex cursor-pointer items-start gap-3 rounded-md border border-border p-3 has-[:checked]:border-accent"
                >
                  <input
                    type="radio"
                    name="invoice-change"
                    value={c.kind}
                    checked={kind === c.kind}
                    onChange={() => {
                      setKind(c.kind);
                      setFailure(null);
                    }}
                    className="mt-1 accent-accent"
                  />
                  <span className="flex flex-col">
                    <span className="text-sm font-medium text-text">{c.label}</span>
                    <span className="text-sm text-text-2">{c.effect}</span>
                  </span>
                </label>
              ))}
            </fieldset>
            <Field
              label="Reason"
              required
              help={`${REASON_MAX} characters at most. It is kept in the audit history.`}
              error={touched ? reasonError : null}
            >
              {(control) => (
                <Textarea
                  {...control}
                  value={reason}
                  disabled={change.isPending}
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
                  disabled={change.isPending}
                  onChange={(e) => setDate(e.target.value)}
                />
              )}
            </Field>
            {failure ? (
              <InlineError
                message={failure.message}
                action={
                  failure.conflict ? (
                    <Button
                      size="compact"
                      onClick={() => {
                        setFailure(null);
                        void refresh();
                      }}
                    >
                      Reload
                    </Button>
                  ) : undefined
                }
              />
            ) : null}
          </form>
        )}
      </DialogContent>
    </Dialog>
  );
}
