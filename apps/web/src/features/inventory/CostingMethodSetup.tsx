//! Choose how stock is valued for a book. Shown wherever stock is set up and no
//! method is active yet: movements stay refused until one is chosen. Weighted
//! average is the only method the server accepts today, so it is the only
//! option offered; the list grows when the server's vocabulary does.

import { useRef, useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Button, Field, InlineError, Select } from "@finops/ui/primitives";

import { newAttemptKey, suiteKeys } from "../suite/api";
import { refusalSentence } from "./errors";
import { chooseCostingMethod } from "./stockApi";

export const COSTING_METHODS: ReadonlyArray<{ value: string; label: string }> = [
  { value: "WEIGHTED_AVERAGE", label: "Weighted average" },
];

/** "WEIGHTED_AVERAGE" as the words a person reads. */
export function costingMethodLabel(method: string): string {
  return COSTING_METHODS.find((m) => m.value === method)?.label ?? "Costing method set";
}

const today = () => new Date().toISOString().slice(0, 10);

/** `inline` is for use inside a dialog, where the dialog's own title is the
 * largest heading. */
export function CostingMethodSetup({
  bookId,
  inline = false,
}: {
  bookId: string;
  inline?: boolean;
}): React.JSX.Element {
  const client = useQueryClient();
  const [method, setMethod] = useState(COSTING_METHODS[0]?.value ?? "WEIGHTED_AVERAGE");
  const [error, setError] = useState<string | null>(null);
  const key = useRef(newAttemptKey("costing"));
  const save = useMutation({
    mutationFn: () =>
      chooseCostingMethod({ book_id: bookId, method, effective_from: today() }, key.current),
    onSuccess: async () => {
      key.current = newAttemptKey("costing");
      await client.invalidateQueries({ queryKey: suiteKeys.root() });
    },
    onError: (reason) => {
      // A refusal is recorded under its key, so the next attempt needs a new one.
      key.current = newAttemptKey("costing");
      setError(refusalSentence(reason, "The costing method could not be set. Try again."));
    },
  });

  return (
    <section aria-label="Costing method" className="flex max-w-reading flex-col gap-3">
      <div className="flex flex-col gap-1">
        <h2
          className={
            inline ? "m-0 text-lg font-medium text-text" : "m-0 text-xl font-semibold text-text"
          }
        >
          Choose how stock is valued
        </h2>
        <p className="m-0 text-sm text-text-2">
          Stock cannot move until a method is chosen. It applies to everything you stock from the
          date you set it.
        </p>
      </div>
      <Field label="Costing method">
        {(c) => (
          <Select
            id={c.id}
            value={method}
            onValueChange={setMethod}
            options={COSTING_METHODS}
            disabled={save.isPending}
          />
        )}
      </Field>
      {error ? <InlineError message={error} /> : null}
      <div>
        <Button
          variant="secondary"
          disabled={save.isPending}
          onClick={() => {
            setError(null);
            save.mutate();
          }}
        >
          {save.isPending ? "Saving…" : "Set costing method"}
        </Button>
      </div>
    </section>
  );
}
