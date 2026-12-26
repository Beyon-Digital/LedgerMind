//! Change whether one purchase line's GST is claimed. The answer is the
//! person's, with a reason that is kept on the bill; "Use the rules" hands the
//! line back.

import { useState } from "react";
import {
  creditPayload,
  creditView,
  statedReasonError,
  type DraftTaxPreview,
  type DraftTaxPreviewLine,
} from "@finops/api-client";
import { RadioGroup, RadioOption } from "@finops/ui/primitives";

import type { DocumentLine } from "../money-in/api";
import { DraftTaxDialog, StatedReason } from "./DraftTaxDialog";
import { saveDraftTax, type DraftTarget } from "./lineTaxApi";

type Answer = "ELIGIBLE" | "INELIGIBLE" | "RULES";

export function CreditDialog({
  line,
  tax,
  lines,
  preview,
  target,
  onSaved,
  onReload,
  onClose,
}: {
  line: DocumentLine;
  tax: DraftTaxPreviewLine;
  lines: readonly DocumentLine[];
  preview: DraftTaxPreview;
  target: DraftTarget;
  onSaved: () => Promise<void> | void;
  onReload: () => Promise<void> | void;
  onClose: () => void;
}): React.JSX.Element {
  const credit = tax.input_credit;
  const overridden = credit?.overridden ?? false;
  const claimed = credit?.eligibility === "ELIGIBLE";
  // Opening it is asking for the other answer.
  const [answer, setAnswer] = useState<Answer>(
    overridden ? (claimed ? "ELIGIBLE" : "INELIGIBLE") : claimed ? "INELIGIBLE" : "ELIGIBLE",
  );
  const [reason, setReason] = useState(credit?.override_reason ?? "");
  const byRules = answer === "RULES";
  return (
    <DraftTaxDialog
      title={`GST credit for line ${line.ordinal}`}
      description={overridden ? line.description : creditView(credit)?.label}
      success="Input credit saved"
      ready={byRules || statedReasonError(reason) === null}
      save={async () => {
        await saveDraftTax(target, {
          lines: creditPayload(
            lines,
            preview,
            line.ordinal,
            byRules ? null : { outcome: answer, reason },
          ),
        });
        await onSaved();
      }}
      onReload={onReload}
      onClose={onClose}
    >
      {({ touched, busy }) => (
        <>
          <RadioGroup
            aria-label="What happens to its GST"
            value={answer}
            onValueChange={(next) => setAnswer(next as Answer)}
            disabled={busy}
          >
            <RadioOption value="ELIGIBLE" title="Claim the credit" />
            <RadioOption value="INELIGIBLE" title="Add it to the cost" />
            {overridden ? <RadioOption value="RULES" title="Use the rules" /> : null}
          </RadioGroup>
          {byRules ? null : (
            <StatedReason value={reason} onChange={setReason} touched={touched} busy={busy} />
          )}
        </>
      )}
    </DraftTaxDialog>
  );
}
