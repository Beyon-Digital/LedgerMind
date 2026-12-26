//! "Change this invoice" — one dialog, three ways to undo or fix an issued
//! invoice: void it, issue a credit note, or cancel and replace. Each states
//! its accounting effect in one sentence and needs a reason. Only a SUCCEEDED
//! receipt counts; approval, closed-period and version-conflict answers show
//! inline in words and keep the dialog open.

import { useMutation, useQueryClient } from "@tanstack/react-query";
import { FilePenLine } from "@finops/ui/icons";
import * as React from "react";
import type { IconName } from "@finops/icons";

import {
  Button,
  ChoiceTiles,
  Dialog,
  DialogClose,
  DialogContent,
  Field,
  InlineError,
  Input,
  Textarea,
} from "@finops/ui/primitives";

import { HeaderAction } from "../../app/HeaderAction";
import { useAttempt } from "../../lib/attempt";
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

const CHOICES: {
  kind: InvoiceChangeKind;
  label: string;
  confirm: string;
  icon: IconName;
}[] = [
  { kind: "void", label: "Void it", confirm: "Void invoice", icon: "error" },
  { kind: "credit", label: "Issue a credit note", confirm: "Issue credit note", icon: "receipt" },
  { kind: "replace", label: "Cancel and replace", confirm: "Cancel and replace", icon: "refresh" },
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
  initial,
}: {
  tenant: string;
  header: DocumentHeader;
  /** Open at once on this correction. */
  initial?: InvoiceChangeKind;
}): React.JSX.Element {
  const queryClient = useQueryClient();
  const [open, setOpen] = React.useState(initial !== undefined);
  const [kind, setKind] = React.useState<InvoiceChangeKind>(initial ?? "void");
  const [reason, setReason] = React.useState("");
  const [date, setDate] = React.useState(() => todayIsoDate());
  const [touched, setTouched] = React.useState(false);
  const [failure, setFailure] = React.useState<{ message: string; conflict: boolean } | null>(null);
  const [done, setDone] = React.useState<Done | null>(null);
  // Opened by state, so the dialog has no trigger to hand focus back to.
  const opener = React.useRef<Element | null>(null);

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

  const attempt = useAttempt("invoice.change");
  const change = useMutation({
    mutationFn: async (): Promise<Done | "replaced"> => {
      const input = { reason: trimmed, accounting_date: date };
      if (kind === "void") {
        await attempt.hold([kind, target, input], (key) => voidInvoice(target, input, key));
        return {
          message: `Invoice ${ref} is voided.`,
          href: null,
          hrefLabel: null,
        };
      }
      if (kind === "credit") {
        const out = await attempt.hold([kind, target, input], (key) =>
          creditInvoice(target, input, key),
        );
        return {
          message: `Credit note${out.document_number ? ` ${out.document_number}` : ""} issued for invoice ${ref}.`,
          href: out.correction_header_id
            ? `/app/sales/credit-notes/${out.correction_header_id}`
            : null,
          hrefLabel: "View credit note",
        };
      }
      const out = await attempt.hold([kind, target, input], (key) =>
        cancelAndReplaceInvoice(target, input, key),
      );
      if (out.replacement_header_id) {
        // The replacement is issued in the same command: open it, not an editor.
        await refresh();
        navigate(`/app/money/invoices/${out.replacement_header_id}`);
        return "replaced";
      }
      return {
        message: `Invoice ${ref} voided and replaced`,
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
      <HeaderAction
        icon={FilePenLine}
        label="Change this invoice"
        onClick={() => onOpenChange(true)}
      />
      <DialogContent
        onOpenAutoFocus={() => {
          opener.current = document.activeElement;
        }}
        onCloseAutoFocus={(event) => {
          event.preventDefault();
          if (opener.current instanceof HTMLElement && opener.current.isConnected) {
            opener.current.focus();
          }
        }}
        title="Change this invoice"
        description={`Corrections to invoice ${ref} can’t be undone.`}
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
            <ChoiceTiles<InvoiceChangeKind>
              label="Correction"
              value={kind}
              disabled={change.isPending}
              className="md:grid-cols-3 lg:grid-cols-3"
              options={CHOICES.map((c) => ({ value: c.kind, label: c.label, icon: c.icon }))}
              onChange={(next) => {
                setKind(next);
                setFailure(null);
              }}
            />
            <Field label="Reason" required error={touched ? reasonError : null}>
              {(control) => (
                <Textarea
                  {...control}
                  placeholder={`Max ${REASON_MAX} characters`}
                  value={reason}
                  disabled={change.isPending}
                  onChange={(e) => setReason(e.target.value)}
                />
              )}
            </Field>
            <Field label="Accounting date" required error={touched ? dateError : null}>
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
