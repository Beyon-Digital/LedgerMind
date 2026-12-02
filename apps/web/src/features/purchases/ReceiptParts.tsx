//! Pieces the receive, return and put-into-stock dialogs share: the quantity
//! boxes, one for each line of the order, and the total the document carries.

import { Field, Input } from "@finops/ui/primitives";

import { formatQty, type Dec } from "../inventory/decimal";
import { entryError, type Entries } from "./receiveModel";
import type { PoLineRow } from "./purchasesApi";

/** One quantity box per line. The label is the line, and a wrong entry is named
 * under its box once the form is sent. */
export function QuantityRows({
  lines,
  entries,
  onChange,
  showErrors,
  placeholder,
  ceiling,
}: {
  lines: readonly PoLineRow[];
  entries: Entries;
  onChange: (poLineId: string, text: string) => void;
  showErrors: boolean;
  /** The empty box's hint, when the line has a limit to show. */
  placeholder?: (line: PoLineRow) => string;
  /** The most a line can take, when it has a ceiling. */
  ceiling?: (line: PoLineRow) => Dec | null;
}): React.JSX.Element {
  return (
    <ul aria-label="Lines" className="m-0 flex list-none flex-col gap-4 p-0">
      {lines.map((line) => {
        const text = entries[line.po_line_id] ?? "";
        const unit = line.uom_code ? ` (${line.uom_code})` : "";
        return (
          <li key={line.po_line_id}>
            <Field
              label={`${line.description}${unit}`}
              error={showErrors ? entryError(text, ceiling?.(line) ?? null) : null}
            >
              {(c) => (
                <Input
                  {...c}
                  value={text}
                  inputMode="decimal"
                  autoComplete="off"
                  placeholder={placeholder?.(line)}
                  className="tabular-nums"
                  onChange={(e) => onChange(line.po_line_id, e.target.value)}
                />
              )}
            </Field>
          </li>
        );
      })}
    </ul>
  );
}

/** A quantity with its unit, as a person reads it in help text. */
export function quantityWithUnit(quantity: Dec, line: Pick<PoLineRow, "uom_code">): string {
  return `${formatQty(quantity)}${line.uom_code ? ` ${line.uom_code}` : ""}`;
}
