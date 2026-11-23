//! The draft's place of supply and where it came from, with a Change action
//! (India workspaces). A change needs a written reason; "work it out
//! automatically" removes an earlier change.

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
  Select,
  Textarea,
} from "@finops/ui/primitives";
import type { DraftTaxHeader, DraftTaxPreviewLine } from "@finops/api-client";

import { GST_STATES, REASON_MAX, headerPlace, reasonError, stateLabel } from "./lineTax";
import { saveDraftTax, type DraftTarget, TaxSaveError } from "./lineTaxApi";

const AUTO = "auto";
const OUTSIDE_INDIA = "export";

const OPTIONS = [
  { value: AUTO, label: "Work it out automatically" },
  { value: OUTSIDE_INDIA, label: "Outside India" },
  ...GST_STATES.map((s) => ({ value: s.code, label: stateLabel(s.code) })),
];

function PlaceDialog({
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
  const [value, setValue] = useState(header.place_of_supply_override?.value ?? AUTO);
  const [reason, setReason] = useState(header.place_of_supply_override?.reason ?? "");
  const [touched, setTouched] = useState(false);
  const [failure, setFailure] = useState<TaxSaveError | null>(null);

  const needsReason = value !== AUTO;
  const whyError = needsReason ? reasonError(reason, "the place of supply") : null;

  const save = useMutation({
    mutationFn: async () => {
      await saveDraftTax(target, {
        place_of_supply: needsReason ? { value, reason: reason.trim() } : { value: AUTO },
      });
      await onSaved();
    },
    onSuccess: () => setOpen(false),
    onError: (error) =>
      setFailure(error instanceof TaxSaveError ? error : new TaxSaveError(String(error), false)),
  });

  const submit = () => {
    setTouched(true);
    setFailure(null);
    if (whyError) return;
    save.mutate();
  };

  const onOpenChange = (next: boolean) => {
    if (save.isPending) return;
    setOpen(next);
    if (next) {
      setValue(header.place_of_supply_override?.value ?? AUTO);
      setReason(header.place_of_supply_override?.reason ?? "");
      setTouched(false);
      setFailure(null);
      save.reset();
    }
  };

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogTrigger asChild>
        <Button variant="ghost" size="compact" aria-label="Change place of supply">
          Change
        </Button>
      </DialogTrigger>
      <DialogContent
        title="Change place of supply"
        description="It decides whether the tax is CGST and SGST, IGST, or zero-rated as an export."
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
          <Field label="Place of supply" required>
            {(control) => (
              <Select
                id={control.id}
                value={value}
                options={OPTIONS}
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

export function PlaceOfSupplyRow({
  header,
  lines,
  target,
  readOnly,
  onSaved,
  onReload,
}: {
  header: DraftTaxHeader;
  lines: readonly DraftTaxPreviewLine[];
  target: DraftTarget;
  readOnly: boolean;
  onSaved: () => Promise<void> | void;
  onReload: () => Promise<void> | void;
}): React.JSX.Element {
  const place = headerPlace(header, lines);
  return (
    <div className="flex items-start justify-between gap-3 py-3">
      <div className="flex min-w-0 flex-col gap-1">
        <p className="text-sm text-text">
          {place.kind === "known" ? (
            <>
              Place of supply: <span className="font-medium">{place.words}</span>
              {place.source ? `, ${place.source}` : ""}
            </>
          ) : place.kind === "varies" ? (
            "Place of supply: differs by line, shown under each line."
          ) : (
            "Place of supply: not known. Add an address for the party, or set it here."
          )}
        </p>
        {place.kind === "known" && place.reason ? (
          <p className="text-xs text-text-3">Reason: {place.reason}</p>
        ) : null}
      </div>
      {readOnly ? null : (
        <PlaceDialog header={header} target={target} onSaved={onSaved} onReload={onReload} />
      )}
    </div>
  );
}
