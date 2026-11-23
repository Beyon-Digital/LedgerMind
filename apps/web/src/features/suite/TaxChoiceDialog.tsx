//! Choose the tax of one draft line: the code the books suggest first, then the
//! other codes that fit, the other active codes, then "No tax". A reason is
//! asked for exactly when the choice differs from what the books determined
//! (requirement 3.3). One primary action; Esc closes.

import { useMutation } from "@tanstack/react-query";
import { useState } from "react";

import {
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  Field,
  InlineError,
  Select,
  Textarea,
  type SelectOption,
} from "@finops/ui/primitives";
import type { DraftTaxPreview, DraftTaxPreviewLine } from "@finops/api-client";

import type { DocumentLine } from "../money-in/api";
import {
  REASON_MAX,
  choiceModel,
  choiceValue,
  codeWordsOf,
  lineSetPayload,
  notTaxableWords,
  parseChoiceValue,
  reasonError,
  reasonRequired,
  unresolvedWords,
} from "./lineTax";
import { saveDraftTax, type DraftTarget, TaxSaveError } from "./lineTaxApi";

export interface TaxChoiceDialogProps {
  line: DocumentLine;
  tax: DraftTaxPreviewLine;
  lines: readonly DocumentLine[];
  preview: DraftTaxPreview;
  target: DraftTarget;
  action: "issue" | "register";
  /** Runs after a saved change, before the dialog closes: refresh the draft. */
  onSaved: () => Promise<void> | void;
  /** The draft moved on under the person: reload it. */
  onReload: () => Promise<void> | void;
  onClose: () => void;
}

/** What the books did with the line, in one sentence above the choice. */
function situation(tax: DraftTaxPreviewLine): string {
  switch (tax.outcome) {
    case "determined":
      return "The books set this from the item and the place of supply.";
    case "not_taxable":
      return notTaxableWords(tax.outcome_reason);
    case "unresolved":
      return unresolvedWords(tax.outcome_reason);
    case "original":
      return "This line mirrors the document it corrects.";
    default:
      return "";
  }
}

export function TaxChoiceDialog({
  line,
  tax,
  lines,
  preview,
  target,
  action,
  onSaved,
  onReload,
  onClose,
}: TaxChoiceDialogProps): React.JSX.Element {
  const model = choiceModel(tax);
  const [value, setValue] = useState<string | null>(
    model.current ? choiceValue(model.current) : null,
  );
  const [reason, setReason] = useState(tax.tax_source === "OVERRIDE" ? (tax.tax_reason ?? "") : "");
  const [touched, setTouched] = useState(false);
  const [failure, setFailure] = useState<TaxSaveError | null>(null);

  const choice = value === null ? null : parseChoiceValue(value);
  const needsReason = choice !== null && reasonRequired(model, choice);
  const choiceError = choice === null ? "Choose a tax code or no tax." : null;
  const whyError = needsReason ? reasonError(reason) : null;

  const save = useMutation({
    mutationFn: async () => {
      if (choice === null) return;
      await saveDraftTax(
        target,
        {
          lines: lineSetPayload(lines, preview, {
            ordinal: line.ordinal,
            choice,
            reason: needsReason ? reason : "",
          }),
        },
        { action, codeWords: codeWordsOf(preview) },
      );
      await onSaved();
    },
    onSuccess: onClose,
    onError: (error) =>
      setFailure(error instanceof TaxSaveError ? error : new TaxSaveError(String(error), false)),
  });

  const submit = () => {
    setTouched(true);
    setFailure(null);
    if (choiceError || whyError) return;
    save.mutate();
  };

  const options: SelectOption[] = model.options;
  const unresolved = tax.outcome === "unresolved";
  const title = unresolved
    ? `Choose a tax code for line ${line.ordinal}`
    : `Change tax for line ${line.ordinal}`;

  return (
    <Dialog open onOpenChange={(open) => (!open && !save.isPending ? onClose() : undefined)}>
      <DialogContent
        title={title}
        description={line.description}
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
          {situation(tax) ? <p className="text-sm text-text-2">{situation(tax)}</p> : null}
          <Field label="Tax code" required error={touched ? choiceError : null}>
            {(control) => (
              <Select
                id={control.id}
                aria-describedby={control["aria-describedby"]}
                invalid={control.invalid}
                value={value ?? ""}
                placeholder="Choose a tax code"
                options={options}
                disabled={save.isPending}
                onValueChange={(next) => {
                  setValue(next);
                  setFailure(null);
                }}
              />
            )}
          </Field>
          {needsReason ? (
            <Field
              label="Reason"
              required
              help={`${REASON_MAX} characters at most. It is kept in the audit history.`}
              error={touched ? whyError : null}
            >
              {(control) => (
                <Textarea
                  {...control}
                  value={reason}
                  disabled={save.isPending}
                  onChange={(event) => setReason(event.target.value)}
                />
              )}
            </Field>
          ) : null}
          {failure ? (
            <InlineError
              message={failure.message}
              action={
                failure.conflict ? (
                  <Button
                    size="compact"
                    onClick={() => {
                      setFailure(null);
                      void Promise.resolve(onReload()).then(onClose);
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
