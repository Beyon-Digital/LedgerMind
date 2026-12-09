//! Pieces the delivery, return and invoice-delivery dialogs share: one quantity
//! box for each line, a wrong entry named under its box once the form is sent.

import { Undo2 } from "@finops/ui/icons";
import { Button, Field, IconChip, Input } from "@finops/ui/primitives";

import { parseDec } from "../inventory/decimal";
import { fmtDate } from "../workbench/helpers";
import type { DeliveryRow } from "./salesApi";
import { deliveryTitle, quantityError, type Entries, type QuantityRow } from "./salesModel";
import { useBaseCurrency } from "../../lib/base-currency";
import { formatAmount } from "@finops/api-client";

/** One quantity box per row. The label is the line and the empty box says how
 * much it can take. */
export function QuantityBoxes({
  rows,
  entries,
  onChange,
  showErrors,
}: {
  rows: readonly QuantityRow[];
  entries: Entries;
  onChange: (id: string, text: string) => void;
  showErrors: boolean;
}): React.JSX.Element {
  return (
    <ul aria-label="Lines" className="m-0 flex list-none flex-col gap-4 p-0">
      {rows.map((row) => {
        const text = entries[row.id] ?? "";
        return (
          <li key={row.id}>
            <Field
              label={`${row.label}${row.unit ? ` (${row.unit})` : ""}`}
              error={showErrors ? quantityError(text, row.ceiling, row.over) : null}
            >
              {(c) => (
                <Input
                  {...c}
                  value={text}
                  inputMode="decimal"
                  autoComplete="off"
                  placeholder={row.placeholder}
                  className="tabular-nums"
                  onChange={(e) => onChange(row.id, e.target.value)}
                />
              )}
            </Field>
          </li>
        );
      })}
    </ul>
  );
}

/** The deliveries and returns recorded against an order or an invoice, newest
 * first. A delivery offers a return; a return says which delivery it corrects. */
export function DeliveryList({
  deliveries,
  returnable,
  onReturn,
}: {
  deliveries: DeliveryRow[];
  returnable: boolean;
  onReturn: (delivery: DeliveryRow) => void;
}): React.JSX.Element {
  const base = useBaseCurrency();
  const refOf = (id: string | null) =>
    deliveries.find((d) => d.delivery_id === id)?.delivery_ref ?? null;
  return (
    <ul aria-label="Deliveries and returns" className="m-0 flex list-none flex-col p-0">
      {deliveries.map((delivery) => {
        const corrects = refOf(delivery.returns_delivery_id);
        const cost = parseDec(delivery.total_value, 4);
        return (
          <li
            key={delivery.delivery_id}
            className="flex flex-wrap items-center justify-between gap-3 border-b border-border py-3"
          >
            <div className="flex min-w-0 items-center gap-3">
              <IconChip icon={delivery.doc_kind === "RETURN" ? "back" : "send"} size="sm" />
              <div className="flex min-w-0 flex-col gap-1">
                <span className="text-sm font-medium text-text">{deliveryTitle(delivery)}</span>
                <span className="text-xs text-text-3">
                  {[
                    fmtDate(delivery.delivery_date),
                    delivery.warehouse_name,
                    corrects ? `Corrects ${corrects}` : null,
                  ]
                    .filter(Boolean)
                    .join(" · ")}
                  {cost && cost.units > 0n ? (
                    <>
                      {" · "}
                      {delivery.doc_kind === "RETURN" ? "Cost reversed " : "Cost "}
                      <span className="whitespace-nowrap tabular-nums">
                        {formatAmount(delivery.total_value, base)}
                      </span>
                    </>
                  ) : null}
                </span>
              </div>
            </div>
            {delivery.doc_kind === "DELIVERY" && returnable ? (
              <Button size="compact" variant="secondary" onClick={() => onReturn(delivery)}>
                <Undo2 aria-hidden="true" />
                Return goods
              </Button>
            ) : null}
          </li>
        );
      })}
    </ul>
  );
}
