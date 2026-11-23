//! Return goods from a delivery that was wrong: stock comes back to the warehouse
//! and location it left from, at the cost it left with, and cost of goods sold is
//! reversed by a new journal. The delivery itself is never edited. The lines shown
//! are the delivery's own, each with what can still come back.

import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Field, Input, InlineError, Skeleton } from "@finops/ui/primitives";

import { stale, workspaceKeys } from "../../lib/query";
import { queryError } from "../../lib/ui-hooks";
import { formatQty } from "../inventory/decimal";
import { dateError, today, useAttempt } from "../inventory/movementData";
import { MovementDialog, PreviewPanel } from "../inventory/MovementParts";
import { QuantityBoxes } from "./DeliveryParts";
import { salesRefusal } from "./errors";
import { getDelivery, returnDelivery, salesKeys, type DeliveryRow } from "./salesApi";
import {
  DELIVERY_REF_MAX,
  chosenRows,
  deliveredSentence,
  quantityChecks,
  returnRows,
  type Entries,
} from "./salesModel";

export function DeliveryReturnDialog({
  delivery,
  onOpenChange,
  onDone,
}: {
  delivery: Pick<DeliveryRow, "delivery_id" | "delivery_ref" | "book_id">;
  onOpenChange: (open: boolean) => void;
  onDone: (message: string) => void;
}): React.JSX.Element {
  const client = useQueryClient();
  const detail = useQuery({
    queryKey: salesKeys.delivery(delivery.delivery_id),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => getDelivery(delivery.delivery_id, { signal }),
  });
  const [reference, setReference] = useState("");
  const [date, setDate] = useState(today);
  const [entries, setEntries] = useState<Entries>({});
  const [submitted, setSubmitted] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const attempt = useAttempt("so-return");

  const rows = returnRows(detail.data?.lines ?? []);
  const chosen = chosenRows(rows, entries);
  const checks = quantityChecks(rows, entries);
  const refError =
    reference.trim().length > DELIVERY_REF_MAX ? `Use up to ${DELIVERY_REF_MAX} characters.` : null;
  const problems = [checks.lines, checks.quantities, refError, dateError(date)].filter(Boolean);
  const nothingLeft = detail.isSuccess && rows.length === 0;

  const save = useMutation({
    mutationFn: () =>
      returnDelivery(
        {
          delivery_id: delivery.delivery_id,
          book_id: delivery.book_id,
          delivery_ref: reference.trim() || null,
          return_date: date,
          lines: chosen.map(({ row, quantity }) => ({
            delivery_line_id: row.id,
            qty: formatQty(quantity),
          })),
        },
        attempt.key(),
      ),
    onSuccess: async (result) => {
      attempt.succeeded();
      await client.invalidateQueries({ queryKey: workspaceKeys.tenant() });
      onDone(deliveredSentence(result, "return"));
      onOpenChange(false);
    },
    onError: (reason) => {
      attempt.failed(reason);
      setError(salesRefusal(reason, "The return could not be recorded. Nothing was recorded."));
    },
  });

  return (
    <MovementDialog
      title="Return goods"
      description={`From ${delivery.delivery_ref}. Stock goes back where it left from, at the cost it left with.`}
      formId="return-delivery-form"
      submitLabel="Return goods"
      pendingLabel="Returning…"
      pending={save.isPending}
      submitDisabled={!detail.isSuccess || nothingLeft}
      locked={attempt.unconfirmed}
      onOpenChange={attempt.close(onOpenChange)}
      error={error}
      onSubmit={() => {
        setSubmitted(true);
        setError(null);
        if (attempt.unconfirmed || problems.length === 0) save.mutate();
      }}
    >
      {detail.isPending ? (
        <div role="status" aria-label="Loading the delivery" className="flex flex-col gap-2">
          <Skeleton className="h-10 w-full" />
          <Skeleton className="h-10 w-full" />
        </div>
      ) : null}
      {detail.error ? <InlineError message={queryError(detail.error)} /> : null}
      {detail.isSuccess && detail.data === null ? (
        <InlineError message="This delivery could not be found. Reload the page and try again." />
      ) : null}
      {nothingLeft ? (
        <p className="m-0 text-sm text-text-2">
          Everything on this delivery has already come back.
        </p>
      ) : null}
      {rows.length > 0 ? (
        <>
          <Field
            label="Return note reference"
            help="Optional. Left empty, the return is numbered after the delivery."
            error={submitted ? refError : null}
          >
            {(c) => (
              <Input
                {...c}
                value={reference}
                maxLength={DELIVERY_REF_MAX}
                autoComplete="off"
                onChange={(e) => setReference(e.target.value)}
              />
            )}
          </Field>
          <Field label="Returned on" required error={submitted ? dateError(date) : null}>
            {(c) => (
              <Input
                {...c}
                type="date"
                value={date}
                className="tabular-nums"
                onChange={(e) => setDate(e.target.value)}
              />
            )}
          </Field>
          <QuantityBoxes
            rows={rows}
            entries={entries}
            showErrors={submitted}
            onChange={(id, text) => setEntries((current) => ({ ...current, [id]: text }))}
          />
          {submitted && checks.quantities ? (
            <p role="alert" className="m-0 text-sm text-danger">
              {checks.quantities}
            </p>
          ) : null}
          {submitted && checks.lines ? (
            <p role="alert" className="m-0 text-sm text-danger">
              {checks.lines}
            </p>
          ) : null}
          {chosen.length > 0 ? (
            <PreviewPanel
              rows={[{ label: "Lines coming back", value: String(chosen.length) }]}
              note={`Cost of goods sold is reversed on ${date}. The delivery stays as it was recorded.`}
            />
          ) : null}
        </>
      ) : null}
    </MovementDialog>
  );
}
