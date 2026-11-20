//! The date the draft's tax is worked out for, with a Change action. A rate
//! that ends or starts on a date is chosen by this date; issuing re-checks it
//! against the issue date.

import { useMutation } from "@tanstack/react-query";
import { useState } from "react";

import {
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  DialogTrigger,
  Field,
  InlineError,
  Input,
} from "@finops/ui/primitives";
import type { DraftTaxHeader } from "@finops/api-client";

import { taxDateLabel } from "./lineTax";
import { saveDraftTax, type DraftTarget, TaxSaveError } from "./lineTaxApi";

const ISO_DATE = /^\d{4}-\d{2}-\d{2}$/;

function DateDialog({
  header,
  target,
  onSaved,
  onReload,
}: {
  header: DraftTaxHeader;
  target: DraftTarget;
  onSaved: () => Promise<void> | void;
  onReload: () => Promise<void> | void;
}): React.JSX.Element {
  const [open, setOpen] = useState(false);
  const [date, setDate] = useState(header.tax_date);
  const [touched, setTouched] = useState(false);
  const [failure, setFailure] = useState<TaxSaveError | null>(null);

  const dateError = ISO_DATE.test(date) ? null : "Pick the date the tax is worked out for.";

  const save = useMutation({
    mutationFn: async () => {
      await saveDraftTax(target, { tax_date: date });
      await onSaved();
    },
    onSuccess: () => setOpen(false),
    onError: (error) =>
      setFailure(error instanceof TaxSaveError ? error : new TaxSaveError(String(error), false)),
  });

  const submit = () => {
    setTouched(true);
    setFailure(null);
    if (dateError) return;
    save.mutate();
  };

  const onOpenChange = (next: boolean) => {
    if (save.isPending) return;
    setOpen(next);
    if (next) {
      setDate(header.tax_date);
      setTouched(false);
      setFailure(null);
      save.reset();
    }
  };

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogTrigger asChild>
        <Button variant="ghost" size="compact" aria-label="Change tax date">
          Change
        </Button>
      </DialogTrigger>
      <DialogContent
        title="Change tax date"
        description="Rates that start or end on a date are chosen by this date. Each line is worked out again."
        footer={
          <>
            <DialogClose asChild>
              <Button disabled={save.isPending}>Cancel</Button>
            </DialogClose>
            <Button variant="primary" disabled={save.isPending} onClick={submit}>
              {save.isPending ? "Saving" : "Save"}
            </Button>
          </>
        }
      >
        <form
          className="flex flex-col gap-4"
          onSubmit={(event) => {
            event.preventDefault();
            submit();
          }}
        >
          <Field label="Tax date" required error={touched ? dateError : null}>
            {(control) => (
              <Input
                {...control}
                type="date"
                value={date}
                disabled={save.isPending}
                onChange={(event) => setDate(event.target.value)}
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
                      void Promise.resolve(onReload()).then(() => setOpen(false));
                    }}
                  >
                    Reload
                  </Button>
                ) : undefined
              }
            />
          ) : null}
        </form>
      </DialogContent>
    </Dialog>
  );
}

export function TaxDateRow({
  header,
  target,
  readOnly,
  onSaved,
  onReload,
}: {
  header: DraftTaxHeader;
  target: DraftTarget;
  readOnly: boolean;
  onSaved: () => Promise<void> | void;
  onReload: () => Promise<void> | void;
}): React.JSX.Element {
  return (
    <div className="flex items-start justify-between gap-3 py-3">
      <p className="text-sm text-text">
        Tax worked out for <span className="font-medium">{taxDateLabel(header.tax_date)}</span>
      </p>
      {readOnly ? null : (
        <DateDialog header={header} target={target} onSaved={onSaved} onReload={onReload} />
      )}
    </div>
  );
}
