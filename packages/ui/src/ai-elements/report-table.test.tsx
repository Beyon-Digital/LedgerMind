import { render, screen, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import { ReportTable, tableToCsv, type ReportTableData } from "./report-table";

const table: ReportTableData = {
  columns: ["Month", "Revenue"],
  rows: [
    ["Jan", "1200.0000"],
    ["Feb", "-900.5000"],
  ],
};

describe("ReportTable", () => {
  it("right-aligns numeric columns in tabular figures and left-aligns text", () => {
    render(<ReportTable title="Revenue" table={table} />);
    expect(screen.getByRole("columnheader", { name: "Revenue" })).toHaveClass("text-right");
    expect(screen.getByRole("columnheader", { name: "Month" })).toHaveClass("text-left");
    const cell = screen.getByRole("cell", { name: "1200.0000" });
    expect(cell).toHaveClass("text-right", "tabular-nums");
    expect(screen.getByRole("cell", { name: "Jan" })).toHaveClass("text-left");
  });

  it("shows money as it came without a currency, and formatted with one", () => {
    const { rerender } = render(<ReportTable table={table} />);
    expect(screen.getByRole("cell", { name: "-900.5000" })).toBeInTheDocument();
    rerender(<ReportTable table={table} currency="INR" />);
    expect(screen.getByRole("cell", { name: "₹1,200.00" })).toBeInTheDocument();
    expect(screen.getByRole("cell", { name: "-₹900.50" })).toBeInTheDocument();
  });

  it("leaves a year column alone even when a currency is given", () => {
    render(
      <ReportTable
        table={{ columns: ["Year", "Revenue"], rows: [["2024", "10.0000"]] }}
        currency="INR"
      />,
    );
    expect(screen.getByRole("cell", { name: "2024" })).toBeInTheDocument();
  });

  it("shows the first 50 rows only", () => {
    const rows = Array.from({ length: 80 }, (_, i) => [`R${i}`, `${i}.0000`]);
    render(<ReportTable table={{ columns: ["Name", "N"], rows }} />);
    const body = screen.getAllByRole("row");
    expect(body).toHaveLength(51);
    expect(screen.queryByText("R50")).not.toBeInTheDocument();
    expect(screen.getByText("R49")).toBeInTheDocument();
  });

  it("keeps the header in view only when the table is tall", () => {
    const few = render(<ReportTable table={table} />);
    expect(few.container.querySelector("thead")).not.toHaveClass("sticky");
    few.unmount();
    const rows = Array.from({ length: 30 }, (_, i) => [`R${i}`, "1.0000"]);
    const { container } = render(<ReportTable table={{ columns: ["A", "B"], rows }} />);
    expect(container.querySelector("thead")).toHaveClass("sticky");
  });

  it("scrolls sideways instead of overflowing the page", () => {
    render(<ReportTable title="Wide" table={table} />);
    expect(screen.getByRole("region", { name: "Wide, table" })).toHaveClass("overflow-x-auto");
  });

  it("says when there are no rows", () => {
    render(<ReportTable table={{ columns: ["A"], rows: [] }} />);
    expect(within(screen.getByRole("table")).getByText("No rows")).toBeInTheDocument();
  });
});

describe("tableToCsv", () => {
  it("writes the header and rows with the exact values", () => {
    expect(tableToCsv(table)).toBe("Month,Revenue\r\nJan,1200.0000\r\nFeb,-900.5000\r\n");
  });

  it("quotes commas, quotes and line breaks", () => {
    const csv = tableToCsv({
      columns: ["Name", "Note"],
      rows: [['Acme, "Inc"', "two\nlines"]],
    });
    expect(csv).toBe('Name,Note\r\n"Acme, ""Inc""","two\nlines"\r\n');
  });

  it("defuses text a spreadsheet would run as a formula, but not negative numbers", () => {
    const csv = tableToCsv({ columns: ["A", "B"], rows: [["=SUM(A1)", "-5.0000"]] });
    expect(csv).toBe("A,B\r\n'=SUM(A1),-5.0000\r\n");
  });

  it("stops at 50 rows like the table", () => {
    const rows = Array.from({ length: 60 }, (_, i) => [String(i)]);
    expect(
      tableToCsv({ columns: ["N"], rows })
        .trim()
        .split("\r\n"),
    ).toHaveLength(51);
  });
});
