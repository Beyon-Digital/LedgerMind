//! Choose how stock is valued for a book. Shown wherever stock is set up and no
//! method is active yet: movements stay refused until one is chosen. Weighted
//! average is the only method the server accepts today, so it is the only
//! option offered; the list grows when the server's vocabulary does.

import { useRef, useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Button, Field, InlineError, SectionTitle, Select } from "@finops/ui/primitives";
import { businessToday } from "@finops/api-client";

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

export function CostingMethodSetup({ bookId }: { bookId: string }): React.JSX.Element {
  const client = useQueryClient();
  const [method, setMethod] = useState(COSTING_METHODS[0]?.value ?? "WEIGHTED_AVERAGE");
  const [error, setError] = useState<string | null>(null);
  const key = useRef(newAttemptKey("costing"));
  const save = useMutation({
    meta: { success: "Costing method set" },
    mutationFn: () =>
      chooseCostingMethod(
        { book_id: bookId, method, effective_from: businessToday() },
        key.current,
      ),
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
      <SectionTitle icon="accounting">Choose how stock is valued</SectionTitle>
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
