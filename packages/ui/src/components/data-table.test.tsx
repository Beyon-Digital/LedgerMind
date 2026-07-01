import { render, screen, within } from "@testing-library/react";
import { type ColumnDef } from "@tanstack/react-table";
import { describe, expect, it } from "vitest";

import { DataTable } from "./data-table";

/**
 * Unit tests for the high-density {@link DataTable}.
 *
 * These cover the empty-data rendering contract (Requirement 4.2) and the
 * sticky-header class application (Requirement 4.3). Property-based row
 * fidelity / selection-bar coverage lives in the dedicated fast-check specs
 * (tasks 3.3 / 3.4); here we pin down the specific examples and edge cases.
 */

interface Row {
  id: string;
  amount: string;
}

const columns: ColumnDef<Row, unknown>[] = [
  { accessorKey: "id", header: "ID" },
  { accessorKey: "amount", header: "Amount" },
];

describe("DataTable", () => {
  it("renders one header row and zero body rows for empty data (Req 4.2, N=0)", () => {
    render(<DataTable columns={columns} data={[]} />);

    // Exactly one header row.
    const headerRows = screen
      .getAllByRole("row")
      .filter((row) => within(row).queryAllByRole("columnheader").length > 0);
    expect(headerRows).toHaveLength(1);

    // Zero body rows: the tbody exists but contains no <tr>.
    const tbody = document.querySelector("tbody");
    expect(tbody).not.toBeNull();
    expect(tbody?.querySelectorAll("tr")).toHaveLength(0);
  });

  it("renders exactly N body rows plus one header row for N data items (Req 4.2)", () => {
    const data: Row[] = [
      { id: "a", amount: "1.00" },
      { id: "b", amount: "2.00" },
      { id: "c", amount: "3.00" },
    ];
    render(<DataTable columns={columns} data={data} enableRowSelection={false} />);

    expect(document.querySelectorAll("thead tr")).toHaveLength(1);
    expect(document.querySelectorAll("tbody tr")).toHaveLength(data.length);
  });

  it("pins the header with sticky classes when stickyHeader is enabled (Req 4.3)", () => {
    render(<DataTable columns={columns} data={[]} stickyHeader />);

    const thead = document.querySelector("thead");
    expect(thead).not.toBeNull();
    expect(thead).toHaveClass("sticky");
    expect(thead).toHaveClass("top-0");
    expect(thead).toHaveClass("z-10");
  });

  it("does not apply sticky classes when stickyHeader is disabled (Req 4.3)", () => {
    render(<DataTable columns={columns} data={[]} stickyHeader={false} />);

    const thead = document.querySelector("thead");
    expect(thead).not.toBeNull();
    expect(thead).not.toHaveClass("sticky");
    expect(thead).not.toHaveClass("top-0");
    expect(thead).not.toHaveClass("z-10");
  });

  it("does not render the selection bar when no rows are selected (Req 4.6)", () => {
    render(<DataTable columns={columns} data={[{ id: "a", amount: "1.00" }]} />);

    expect(screen.queryByRole("status")).toBeNull();
  });
});
