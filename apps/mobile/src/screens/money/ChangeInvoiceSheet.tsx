//! Voiding an issued invoice, or replacing it with a draft of the same lines.

import React, { useState } from "react";

import {
  CommandSheet,
  ReasonAndDate,
  today,
} from "../../components/command-sheet";
import {
  replaceInvoice,
  voidInvoice,
  type InvoiceTarget,
} from "../../lib/changes";
import { useSalesCommand } from "../sales/parts";

export function ChangeInvoiceSheet({
  kind,
  reference,
  target,
  onClose,
  onDone,
}: {
  /** Null while closed. */
  kind: "void" | "replace" | null;
  /** The invoice's number. */
  reference: string;
  target: InvoiceTarget;
  onClose: () => void;
  /** With the replacement's id when there is one. */
  onDone: (replacement: string | null) => void;
}): React.JSX.Element {
  const [reason, setReason] = useState("");
  const [date, setDate] = useState(() => today());
  // Kept while the sheet slides away, so its words do not change under it.
  const [shown, setShown] = useState<"void" | "replace">("void");
  if (kind && kind !== shown) setShown(kind);
  const input = { reason: reason.trim(), accounting_date: date };
  const command = useSalesCommand<string | null>({
    prefix: `invoice-${shown}`,
    run: async (key) => {
      if (shown === "replace") return replaceInvoice(target, input, key);
      await voidInvoice(target, input, key);
      return null;
    },
    fallback: "The invoice was not changed.",
    success: shown === "replace" ? "Invoice replaced" : "Invoice voided",
    onDone,
  });
  const replacing = shown === "replace";
  return (
    <CommandSheet
      open={kind !== null}
      title={`${replacing ? "Replace" : "Void"} ${reference}`}
      detail={
        replacing
          ? "Voids it and opens a draft with the same lines."
          : "Reverses its entry. The number is kept."
      }
      confirm={replacing ? "Void and replace" : "Void invoice"}
      destructive
      ready={input.reason !== ""}
      command={command}
      onClose={onClose}
    >
      {(locked) => (
        <ReasonAndDate
          reason={reason}
          onReason={setReason}
          date={date}
          onDate={setDate}
          locked={locked}
        />
      )}
    </CommandSheet>
  );
}
