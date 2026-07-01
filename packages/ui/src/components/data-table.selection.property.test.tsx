import { render, screen, within } from "@testing-library/react";
import { fireEvent } from "@testing-library/dom";
import type { ColumnDef } from "@tanstack/react-table";
import * as fc from "fast-check";
import { describe, expect, test } from "vitest";

import { DataTable } from "./data-table";

/**
 * Property 6: Selection bar visibility.
 *
 * Validates: Requirements 4.5, 4.6, 4.7
 *
 * ∀ render/selection states, the reported selected-row count equals the number
 * of currently checked row checkboxes, and the floating Selection_Bar (the
 * `role="status"` element reading "{n} selected") is visible ⟺ that count is
 * greater than zero.
 *
 * Strategy: render a `DataTable` over an arbitrary-length data array, then drive
 * an arbitrary subset of the per-row "Select row" checkboxes into the checked
 * state by toggling them. After each simulated selection state we assert the
 * two parts of the property:
 *   (a) count fidelity   — reported count == number of checked row checkboxes
 *   (b) visibility iff   — Selection_Bar present ⟺ count > 0
 */

interface Row {
  id: string;
  label: string;
}

const columns: ColumnDef<Row, unknown>[] = [
  { accessorKey: "label", header: "Label" },
];

/** Build N distinct data rows. */
function makeData(n: number): Row[] {
  return Array.from({ length: n }, (_, i) => ({
    id: `row-${i}`,
    label: `Row ${i}`,
  }));
}

/** The current set of per-row "Select row" checkboxes, in DOM order. */
function rowCheckboxes(): HTMLInputElement[] {
  return screen.queryAllByRole("checkbox", {
    name: "Select row",
  }) as HTMLInputElement[];
}

/** The number of currently checked per-row checkboxes. */
function checkedRowCount(): number {
  return rowCheckboxes().filter((cb) => cb.checked).length;
}

/** The Selection_Bar (role="status") if present, else null. */
function selectionBar(): HTMLElement | null {
  return screen.queryByRole("status");
}

/** Parse the reported count rendered inside the Selection_Bar ("{n} selected"). */
function reportedCount(): number {
  const bar = selectionBar();
  if (!bar) return 0;
  const match = /(\d+)\s+selected/.exec(bar.textContent ?? "");
  return match ? Number(match[1]) : NaN;
}

describe("Property 6: Selection bar visibility", () => {
  test("count fidelity and bar-visible-iff-count>0 across arbitrary selection states", () => {
    fc.assert(
      fc.property(
        // rowCount: small but covers the empty table (0) up to a dense table.
        fc.integer({ min: 0, max: 8 }),
        // For each row, whether the test intends to toggle its checkbox on.
        // A long boolean stream we slice per render to a per-row mask.
        fc.array(fc.boolean(), { minLength: 0, maxLength: 8 }),
        (rowCount, toggleStream) => {
          const { unmount } = render(
            <DataTable columns={columns} data={makeData(rowCount)} />,
          );

          const boxes = rowCheckboxes();
          // One selection checkbox per body row (and exactly rowCount rows).
          expect(boxes).toHaveLength(rowCount);

          // Initial state: nothing selected -> no bar.
          expect(checkedRowCount()).toBe(0);
          expect(selectionBar()).toBeNull();

          // Toggle an arbitrary subset of rows on, asserting the invariant
          // after every individual toggle so we cover many selection states.
          let intendedChecked = 0;
          for (let i = 0; i < boxes.length; i++) {
            const box = boxes[i];
            if (box && toggleStream[i]) {
              fireEvent.click(box);
              intendedChecked += 1;

              const count = checkedRowCount();
              expect(count).toBe(intendedChecked);

              const bar = selectionBar();
              if (count > 0) {
                // (b) visible iff count > 0
                expect(bar).not.toBeNull();
                // (a) reported count equals number of checked rows
                expect(reportedCount()).toBe(count);
                // The bar lives inside the rendered table region.
                expect(within(bar!).getByText(`${count} selected`)).toBeTruthy();
              } else {
                expect(bar).toBeNull();
              }
            }
          }

          // Final reconciliation of the property for the resulting state.
          const finalCount = checkedRowCount();
          if (finalCount > 0) {
            expect(selectionBar()).not.toBeNull();
            expect(reportedCount()).toBe(finalCount);
          } else {
            expect(selectionBar()).toBeNull();
          }

          // Now toggle every checked row back off and confirm the bar
          // disappears exactly when the count returns to zero.
          for (let i = 0; i < boxes.length; i++) {
            const box = boxes[i];
            if (box?.checked) {
              fireEvent.click(box);
              const count = checkedRowCount();
              if (count > 0) {
                expect(selectionBar()).not.toBeNull();
                expect(reportedCount()).toBe(count);
              } else {
                expect(selectionBar()).toBeNull();
              }
            }
          }

          // Fully cleared.
          expect(checkedRowCount()).toBe(0);
          expect(selectionBar()).toBeNull();

          unmount();
        },
      ),
      { numRuns: 100 },
    );
  });

  test('"select all" header toggle: bar reports full count and hides when cleared', () => {
    fc.assert(
      fc.property(fc.integer({ min: 1, max: 8 }), (rowCount) => {
        const { unmount } = render(
          <DataTable columns={columns} data={makeData(rowCount)} />,
        );

        const selectAll = screen.getByRole("checkbox", {
          name: "Select all rows",
        });

        // Select all -> count == rowCount and bar visible.
        fireEvent.click(selectAll);
        expect(checkedRowCount()).toBe(rowCount);
        expect(selectionBar()).not.toBeNull();
        expect(reportedCount()).toBe(rowCount);

        // Clear all -> count == 0 and bar hidden.
        fireEvent.click(selectAll);
        expect(checkedRowCount()).toBe(0);
        expect(selectionBar()).toBeNull();

        unmount();
      }),
      { numRuns: 50 },
    );
  });
});
