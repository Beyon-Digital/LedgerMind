import { render } from "@testing-library/react";
import fc from "fast-check";
import type { ColumnDef } from "@tanstack/react-table";
import { describe, expect, it } from "vitest";

import { DataTable } from "./data-table";

/**
 * Property-based tests for the high-density {@link DataTable}.
 *
 * Property 5: Table fidelity
 * ∀ inputs `data`, `DataTable` renders exactly `|data|` body rows and never
 * mutates `data`.
 *
 * **Validates: Requirements 4.2, 4.4**
 */

interface LedgerRow {
  id: string;
  postedAt: string;
  description: string;
  debits: string;
  credits: string;
}

const columns: ColumnDef<LedgerRow, string>[] = [
  { id: "postedAt", accessorKey: "postedAt", header: "Posted" },
  { id: "description", accessorKey: "description", header: "Description" },
  { id: "debits", accessorKey: "debits", header: "Debits" },
  { id: "credits", accessorKey: "credits", header: "Credits" },
];

/** Generator for an arbitrary ledger row datum. */
const rowArb: fc.Arbitrary<LedgerRow> = fc.record({
  id: fc.string(),
  postedAt: fc.string(),
  description: fc.string(),
  debits: fc.string(),
  credits: fc.string(),
});

/**
 * Generator for arbitrary `data` arrays. Length is constrained to a modest
 * range (including the empty array) to keep DOM rendering fast while still
 * exercising the N = 0 boundary and varied non-empty lengths.
 */
const dataArb: fc.Arbitrary<LedgerRow[]> = fc.array(rowArb, {
  minLength: 0,
  maxLength: 30,
});

describe("DataTable — Property 5: Table fidelity", () => {
  it("renders exactly |data| body rows and never mutates the input data (Requirements 4.2, 4.4)", () => {
    fc.assert(
      fc.property(dataArb, (data) => {
        // Deep snapshot of the input prior to render, used to prove the
        // component performs no in-place mutation (Requirement 4.4).
        const snapshot = structuredClone(data);

        const { container, unmount } = render(
          <DataTable columns={columns} data={data} />,
        );

        try {
          // Requirement 4.2: exactly N body rows for N data items.
          const bodyRows = container.querySelectorAll("tbody tr");
          expect(bodyRows).toHaveLength(data.length);

          // Exactly one header row is always present (single header group).
          const headerRows = container.querySelectorAll("thead tr");
          expect(headerRows).toHaveLength(1);

          // Requirement 4.4: the input array is structurally unchanged.
          expect(data).toStrictEqual(snapshot);
          expect(data).toHaveLength(snapshot.length);
        } finally {
          // Unmount between iterations so each property run starts clean.
          unmount();
        }
      }),
      { numRuns: 100 },
    );
  });
});
