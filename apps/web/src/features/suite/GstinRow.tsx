//! Which of the workspace's own GSTINs a draft belongs to. It shows only when
//! there are several: the server says nothing about it otherwise.

import { useState } from "react";
import type { DocumentGstRegistration, DraftTaxHeader } from "@finops/api-client";
import { Button, RadioGroup, RadioOption } from "@finops/ui/primitives";

import { DraftTaxDialog } from "./DraftTaxDialog";
import { stateLabel } from "./lineTax";
import { saveDraftTax, type DraftTarget } from "./lineTaxApi";

const AUTO = "auto";

const SOURCE_WORDS: Record<DocumentGstRegistration["chosen"]["source"], string> = {
  original: "the GSTIN of the document it corrects",
  stated: "chosen by you",
  codes: "from its tax codes",
  series: "from its number series",
  settled: "as worked out earlier",
  default: "your default",
};

interface RowProps {
  header: DraftTaxHeader;
  target: DraftTarget;
  readOnly: boolean;
  onSaved: () => Promise<void> | void;
  onReload: () => Promise<void> | void;
}

function GstinDialog({
  registration,
  target,
  onSaved,
  onReload,
  onClose,
}: Omit<RowProps, "header" | "readOnly"> & {
  registration: DocumentGstRegistration;
  onClose: () => void;
}): React.JSX.Element {
  const { chosen, options } = registration;
  const [value, setValue] = useState<string>(chosen.registration_id);
  return (
    <DraftTaxDialog
      title="Which GSTIN it belongs to"
      description="Its tax is worked out again for that state."
      success="GSTIN saved"
      ready
      save={async () => {
        await saveDraftTax(target, { tax_registration_id: value });
        await onSaved();
      }}
      onReload={onReload}
      onClose={onClose}
    >
      {({ busy }) => (
        <RadioGroup
          aria-label="Which GSTIN it belongs to"
          value={value}
          onValueChange={setValue}
          disabled={busy}
        >
          {options.map((option) => (
            <RadioOption
              key={option.registration_id}
              value={option.registration_id}
              title={option.registration_number}
              description={`${stateLabel(option.registration_number.slice(0, 2))}${option.is_default ? " · your default" : ""}`}
            />
          ))}
          {chosen.source === "stated" ? (
            <RadioOption value={AUTO} title="Work it out automatically" />
          ) : null}
        </RadioGroup>
      )}
    </DraftTaxDialog>
  );
}

export function GstinRow({
  header,
  target,
  readOnly,
  onSaved,
  onReload,
}: RowProps): React.JSX.Element | null {
  const [open, setOpen] = useState(false);
  const registration = header.registration;
  if (!registration || registration.options.length < 2) return null;
  const { chosen } = registration;
  return (
    <div className="flex items-start justify-between gap-3 py-3">
      <p className="min-w-0 break-words text-sm text-text">
        Your GSTIN: <span className="font-medium">{chosen.registration_number}</span>,{" "}
        {SOURCE_WORDS[chosen.source]}
      </p>
      {/* A correction always stays with the document it corrects. */}
      {readOnly || chosen.source === "original" ? null : (
        <Button
          variant="ghost"
          size="compact"
          aria-label="Change which GSTIN it belongs to"
          onClick={() => setOpen(true)}
        >
          Change
        </Button>
      )}
      {open ? (
        <GstinDialog
          registration={registration}
          target={target}
          onSaved={onSaved}
          onReload={onReload}
          onClose={() => setOpen(false)}
        />
      ) : null}
    </div>
  );
}
