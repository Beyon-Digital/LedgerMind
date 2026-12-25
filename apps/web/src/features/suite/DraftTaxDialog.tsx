//! The frame of a dialog that changes one thing about a draft's tax: Cancel and
//! Save, the refusal in words, and Reload when the draft moved on meanwhile.

import { useMutation } from "@tanstack/react-query";
import { useState } from "react";

import {
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  Field,
  InlineError,
  Textarea,
} from "@finops/ui/primitives";
import { statedReasonError } from "@finops/api-client";

import { TaxSaveError } from "./lineTaxApi";

export function DraftTaxDialog({
  title,
  description,
  success,
  action = "Save",
  ready,
  save,
  onReload,
  onClose,
  children,
}: {
  title: string;
  description?: string;
  /** What the toast says once it is saved. */
  success: string;
  action?: string;
  /** Whether what was entered can be sent. The fields say what is wrong. */
  ready: boolean;
  save: () => Promise<void>;
  onReload: () => Promise<void> | void;
  onClose: () => void;
  children: (state: { touched: boolean; busy: boolean }) => React.ReactNode;
}): React.JSX.Element {
  const [touched, setTouched] = useState(false);
  const saving = useMutation({ meta: { success }, mutationFn: save, onSuccess: onClose });
  const failure = saving.error
    ? saving.error instanceof TaxSaveError
      ? saving.error
      : new TaxSaveError(saving.error.message, false)
    : null;
  const submit = () => {
    setTouched(true);
    if (ready) saving.mutate();
  };
  return (
    <Dialog open onOpenChange={(open) => (!open && !saving.isPending ? onClose() : undefined)}>
      <DialogContent
        title={title}
        description={description}
        footer={
          <>
            <DialogClose asChild>
              <Button disabled={saving.isPending}>Cancel</Button>
            </DialogClose>
            <Button variant="primary" pending={saving.isPending} onClick={submit}>
              {action}
            </Button>
          </>
        }
      >
        <form
          className="flex flex-col gap-4"
          onSubmit={(event) => {
            event.preventDefault();
            // The page behind it is often a form too.
            event.stopPropagation();
            submit();
          }}
        >
          {children({ touched, busy: saving.isPending })}
          {failure ? (
            <InlineError
              message={failure.message}
              action={
                failure.conflict ? (
                  <Button
                    size="compact"
                    onClick={() => void Promise.resolve(onReload()).then(onClose)}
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

/** The reason kept with a change to what the rules decided. */
export function StatedReason({
  value,
  onChange,
  touched,
  busy,
}: {
  value: string;
  onChange: (value: string) => void;
  touched: boolean;
  busy: boolean;
}): React.JSX.Element {
  return (
    <Field label="Reason" required error={touched ? statedReasonError(value) : null}>
      {(control) => (
        <Textarea
          {...control}
          value={value}
          disabled={busy}
          onChange={(event) => onChange(event.target.value)}
        />
      )}
    </Field>
  );
}
