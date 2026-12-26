//! Who pays the GST of a bill: the supplier charges it, or the business owes it
//! itself (reverse charge). The rules decide from the items and the supplier; a
//! person may state the opposite with a reason.

import { useState } from "react";
import {
  statedReasonError,
  type DraftTaxHeader,
  type DraftTaxPreviewLine,
} from "@finops/api-client";
import { Button, RadioGroup, RadioOption } from "@finops/ui/primitives";

import { DraftTaxDialog, StatedReason } from "./DraftTaxDialog";
import { saveDraftTax, type DraftTarget } from "./lineTaxApi";

type Answer = "SUPPLIER" | "SELF" | "RULES";

interface RowProps {
  header: DraftTaxHeader;
  lines: readonly DraftTaxPreviewLine[];
  target: DraftTarget;
  readOnly: boolean;
  onSaved: () => Promise<void> | void;
  onReload: () => Promise<void> | void;
}

const isReverse = (lines: readonly DraftTaxPreviewLine[]) =>
  lines.some((l) => l.charge_basis === "REVERSE_CHARGE");

function ReverseChargeDialog({
  header,
  lines,
  target,
  onSaved,
  onReload,
  onClose,
}: Omit<RowProps, "readOnly"> & { onClose: () => void }): React.JSX.Element {
  const stated = header.reverse_charge_override ?? null;
  const reverse = stated ? stated.value : isReverse(lines);
  const [answer, setAnswer] = useState<Answer>(
    stated ? (reverse ? "SELF" : "SUPPLIER") : reverse ? "SUPPLIER" : "SELF",
  );
  const [reason, setReason] = useState(stated?.reason ?? "");
  const byRules = answer === "RULES";
  return (
    <DraftTaxDialog
      title="Who pays the GST"
      success="Reverse charge saved"
      ready={byRules || statedReasonError(reason) === null}
      save={async () => {
        await saveDraftTax(
          target,
          {
            tax_inputs: {
              reverse_charge: byRules ? null : { value: answer === "SELF", reason: reason.trim() },
            },
          },
          { action: "register" },
        );
        await onSaved();
      }}
      onReload={onReload}
      onClose={onClose}
    >
      {({ touched, busy }) => (
        <>
          <RadioGroup
            aria-label="Who pays the GST"
            value={answer}
            onValueChange={(next) => setAnswer(next as Answer)}
            disabled={busy}
          >
            <RadioOption value="SUPPLIER" title="The supplier charged it" />
            <RadioOption value="SELF" title="You pay it: reverse charge" />
            {stated ? <RadioOption value="RULES" title="Use the rules" /> : null}
          </RadioGroup>
          {byRules ? null : (
            <StatedReason value={reason} onChange={setReason} touched={touched} busy={busy} />
          )}
        </>
      )}
    </DraftTaxDialog>
  );
}

export function ReverseChargeRow(props: RowProps): React.JSX.Element | null {
  const { header, lines, readOnly } = props;
  const [open, setOpen] = useState(false);
  // A server that does not know the answer says nothing at all.
  if (header.reverse_charge_override === undefined) return null;
  const stated = header.reverse_charge_override;
  const reverse = stated ? stated.value : isReverse(lines);
  return (
    <div className="flex items-start justify-between gap-3 py-3">
      <div className="flex min-w-0 flex-col gap-1">
        <p className="text-sm text-text">
          GST paid by{" "}
          <span className="font-medium">{reverse ? "you: reverse charge" : "the supplier"}</span>
          {stated ? ", set by you" : ""}
        </p>
        {stated ? <p className="text-xs text-text-3">Reason: {stated.reason}</p> : null}
      </div>
      {readOnly ? null : (
        <Button
          variant="ghost"
          size="compact"
          aria-label="Change who pays the GST"
          onClick={() => setOpen(true)}
        >
          Change
        </Button>
      )}
      {open ? <ReverseChargeDialog {...props} onClose={() => setOpen(false)} /> : null}
    </div>
  );
}
