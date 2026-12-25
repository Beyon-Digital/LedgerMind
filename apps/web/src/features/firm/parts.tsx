//! Small pieces the firm screens share: a member's name, and the one-time link
//! with its Copy button.

import { useRef, useState } from "react";
import { Copy } from "@finops/ui/icons";
import { Button, DialogClose, Field, Input } from "@finops/ui/primitives";

/**
 * A link that is shown once. The address is held by the caller in component
 * state only and is gone when the dialog closes: never in the query cache,
 * storage or logs.
 */
export function OneTimeLink({ label, url }: { label: string; url: string }): React.JSX.Element {
  const [note, setNote] = useState("");
  const field = useRef<HTMLInputElement>(null);

  const copy = async () => {
    try {
      await navigator.clipboard.writeText(url);
      setNote("Copied");
    } catch {
      field.current?.focus();
      field.current?.select();
      setNote("The link is selected. Copy it with your keyboard.");
    }
  };

  return (
    <div className="flex flex-col gap-4">
      <Field label={label} help="Shown once. Single use.">
        {({ id, ...aria }) => (
          <div className="flex flex-wrap gap-2">
            <Input
              {...aria}
              id={id}
              ref={field}
              readOnly
              value={url}
              className="min-w-0 flex-1"
              onFocus={(event) => event.currentTarget.select()}
            />
            <Button variant="secondary" onClick={() => void copy()}>
              <Copy aria-hidden="true" />
              Copy link
            </Button>
          </div>
        )}
      </Field>
      <p role="status" aria-live="polite" className="min-h-5 text-sm text-text-2">
        {note}
      </p>
      <div className="flex justify-end gap-2">
        <DialogClose asChild>
          <Button variant="primary">Done</Button>
        </DialogClose>
      </div>
    </div>
  );
}

/** The name a firm member goes by: the note on the link they joined through.
 * LedgerMind holds no names or emails. */
export function memberName(person: { label: string | null }): string {
  return person.label?.trim() || "Member";
}
