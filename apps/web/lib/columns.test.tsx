import type { CellContext } from "@tanstack/react-table";
import { render } from "@testing-library/react";
import type { ReactElement } from "react";
import { describe, expect, it } from "vitest";

import { ledgerColumns, type LedgerRow } from "./columns";

/**
 * Tests for the ledger column definitions.
 *
 * Verifies that monetary cells (debits, credits) apply the `tabular-nums`
 * font-variant-numeric class so figures align in columns (Requirement 2.4).
 */
function renderMonetaryCell(
  accessorKey: "debits" | "credits",
  value: string,
): HTMLElement {
  const column = ledgerColumns.find(
    (col) => "accessorKey" in col && col.accessorKey === accessorKey,
  );
  if (!column || typeof column.cell !== "function") {
    throw new Error(`Expected a cell renderer for "${accessorKey}"`);
  }

  const row = { original: { [accessorKey]: value } as unknown as LedgerRow };
  // The ledger cells only read `row.original`, so a minimal context suffices.
  const element = column.cell({
    row,
  } as unknown as CellContext<LedgerRow, unknown>) as ReactElement;

  const { container } = render(element);
  return container.firstElementChild as HTMLElement;
}

describe("ledgerColumns monetary cells", () => {
  it("applies tabular-nums to the debits cell", () => {
    const cell = renderMonetaryCell("debits", "1,200.00");

    expect(cell).toHaveClass("tabular-nums");
    expect(cell).toHaveTextContent("1,200.00");
  });

  it("applies tabular-nums to the credits cell", () => {
    const cell = renderMonetaryCell("credits", "3,450.75");

    expect(cell).toHaveClass("tabular-nums");
    expect(cell).toHaveTextContent("3,450.75");
  });

  it("right-aligns the monetary cells", () => {
    const cell = renderMonetaryCell("debits", "0.00");

    // Right alignment plus tabular-nums is how the figures line up vertically.
    expect(cell).toHaveClass("text-right");
  });
});
