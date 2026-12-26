import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { describe, expect, it, vi } from "vitest";

import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
  TableSelectCell,
  TableSelectHead,
  useRowSelection,
  type TableSort,
} from "./table";

const invoices = [
  { id: "a", number: "INV-0041", customer: "Acme Supplies", total: "1,250.0000" },
  { id: "b", number: "INV-0042", customer: "Zenith Traders", total: "980.5000" },
  { id: "c", number: "INV-0043", customer: "Northwind", total: "12,000.0000" },
];

function Invoices({
  rows = invoices,
  onSelectedChange,
}: {
  rows?: typeof invoices;
  onSelectedChange?: (selected: ReadonlySet<string>) => void;
}) {
  const [sort, setSort] = useState<TableSort>("none");
  const selection = useRowSelection(
    rows.map((row) => row.id),
    { onSelectedChange },
  );
  return (
    <Table aria-label="Invoices">
      <TableHeader>
        <TableRow>
          <TableSelectHead
            checked={selection.headChecked}
            onCheckedChange={selection.toggleAll}
            label="Select all invoices"
          />
          <TableHead
            sort={sort}
            onSort={() => setSort(sort === "ascending" ? "descending" : "ascending")}
          >
            Number
          </TableHead>
          <TableHead>Customer</TableHead>
          <TableHead numeric>Total</TableHead>
        </TableRow>
      </TableHeader>
      <TableBody>
        {rows.map((row) => (
          <TableRow key={row.id} selected={selection.isSelected(row.id)}>
            <TableSelectCell
              checked={selection.isSelected(row.id)}
              onCheckedChange={(checked) => selection.toggle(row.id, checked)}
              label={`Select invoice ${row.number}`}
            />
            <TableCell>{row.number}</TableCell>
            <TableCell>{row.customer}</TableCell>
            <TableCell numeric>{row.total}</TableCell>
          </TableRow>
        ))}
      </TableBody>
    </Table>
  );
}

describe("Table", () => {
  it("is a named, semantic table with column headers and rows", () => {
    render(<Invoices />);
    const table = screen.getByRole("table", { name: "Invoices" });
    expect(table.tagName).toBe("TABLE");
    expect(within(table).getAllByRole("row")).toHaveLength(4);
    const customer = screen.getByRole("columnheader", { name: "Customer" });
    expect(customer.tagName).toBe("TH");
    expect(customer).toHaveAttribute("scope", "col");
    // A heading that cannot sort says nothing about order.
    expect(customer).not.toHaveAttribute("aria-sort");
    expect(screen.getByRole("cell", { name: "Zenith Traders" }).tagName).toBe("TD");
  });

  it("right-aligns figures in tabular numerals and never wraps them", () => {
    render(<Invoices />);
    const figure = screen.getByRole("cell", { name: "1,250.0000" });
    expect(figure).toHaveAttribute("data-numeric", "true");
    const classes = figure.className.split(" ");
    expect(classes).toEqual(expect.arrayContaining(["text-right", "tabular-nums"]));
    expect(classes).toContain("whitespace-nowrap");
    expect(screen.getByRole("columnheader", { name: "Total" }).className).toContain("text-right");
    const text = screen.getByRole("cell", { name: "Acme Supplies" });
    expect(text).not.toHaveAttribute("data-numeric");
    expect(text.className).not.toContain("tabular-nums");
  });

  it("sorts from a button in the heading and reports the order with aria-sort", async () => {
    const user = userEvent.setup();
    render(<Invoices />);
    const heading = screen.getByRole("columnheader", { name: "Number" });
    expect(heading).toHaveAttribute("aria-sort", "none");
    const button = within(heading).getByRole("button", { name: "Number" });
    expect(button).toHaveAttribute("data-slot", "table-sort");
    await user.click(button);
    expect(heading).toHaveAttribute("aria-sort", "ascending");
    // The same button from the keyboard.
    button.focus();
    await user.keyboard("{Enter}");
    expect(heading).toHaveAttribute("aria-sort", "descending");
    await user.keyboard(" ");
    expect(heading).toHaveAttribute("aria-sort", "ascending");
  });

  it("only asks for a sort: the caller decides the order", async () => {
    const user = userEvent.setup();
    const onSort = vi.fn();
    render(
      <Table aria-label="Bills">
        <TableHeader>
          <TableRow>
            <TableHead numeric sort="descending" onSort={onSort}>
              Due
            </TableHead>
          </TableRow>
        </TableHeader>
        <TableBody />
      </Table>,
    );
    const heading = screen.getByRole("columnheader", { name: "Due" });
    expect(heading).toHaveAttribute("aria-sort", "descending");
    await user.click(within(heading).getByRole("button"));
    expect(onSort).toHaveBeenCalledTimes(1);
    expect(heading).toHaveAttribute("aria-sort", "descending");
  });

  it("selects rows one at a time, with the header box mixed until all are chosen", async () => {
    const user = userEvent.setup();
    const onSelectedChange = vi.fn();
    render(<Invoices onSelectedChange={onSelectedChange} />);
    const all = screen.getByRole("checkbox", { name: "Select all invoices" });
    const first = screen.getByRole("checkbox", { name: "Select invoice INV-0041" });
    expect(all).toHaveAttribute("aria-checked", "false");

    await user.click(first);
    expect(first).toHaveAttribute("aria-checked", "true");
    expect(all).toHaveAttribute("aria-checked", "mixed");
    expect(first.closest("tr")).toHaveAttribute("data-state", "selected");
    expect(onSelectedChange).toHaveBeenLastCalledWith(new Set(["a"]));

    await user.click(screen.getByRole("checkbox", { name: "Select invoice INV-0042" }));
    await user.click(screen.getByRole("checkbox", { name: "Select invoice INV-0043" }));
    expect(all).toHaveAttribute("aria-checked", "true");

    await user.click(first);
    expect(all).toHaveAttribute("aria-checked", "mixed");
    expect(first.closest("tr")).not.toHaveAttribute("data-state");
  });

  it("selects and clears every listed row from the header box, by keyboard", async () => {
    const user = userEvent.setup();
    const onSelectedChange = vi.fn();
    render(<Invoices onSelectedChange={onSelectedChange} />);
    const all = screen.getByRole("checkbox", { name: "Select all invoices" });
    await user.tab();
    expect(all).toHaveFocus();
    await user.keyboard(" ");
    expect(onSelectedChange).toHaveBeenLastCalledWith(new Set(["a", "b", "c"]));
    for (const box of screen.getAllByRole("checkbox")) {
      expect(box).toHaveAttribute("aria-checked", "true");
    }
    await user.keyboard(" ");
    expect(onSelectedChange).toHaveBeenLastCalledWith(new Set());
    for (const box of screen.getAllByRole("checkbox")) {
      expect(box).toHaveAttribute("aria-checked", "false");
    }
  });

  it("turns a mixed header box into all rows chosen", async () => {
    const user = userEvent.setup();
    render(<Invoices />);
    await user.click(screen.getByRole("checkbox", { name: "Select invoice INV-0042" }));
    const all = screen.getByRole("checkbox", { name: "Select all invoices" });
    expect(all).toHaveAttribute("aria-checked", "mixed");
    await user.click(all);
    expect(all).toHaveAttribute("aria-checked", "true");
  });

  it("keeps rows chosen on another page and answers for the page on screen", async () => {
    const user = userEvent.setup();
    const onSelectedChange = vi.fn();
    const { rerender } = render(
      <Invoices rows={invoices.slice(0, 2)} onSelectedChange={onSelectedChange} />,
    );
    await user.click(screen.getByRole("checkbox", { name: "Select all invoices" }));
    expect(onSelectedChange).toHaveBeenLastCalledWith(new Set(["a", "b"]));
    // The next page by cursor: a different set of rows.
    rerender(<Invoices rows={invoices.slice(2)} onSelectedChange={onSelectedChange} />);
    const all = screen.getByRole("checkbox", { name: "Select all invoices" });
    expect(all).toHaveAttribute("aria-checked", "false");
    await user.click(all);
    expect(onSelectedChange).toHaveBeenLastCalledWith(new Set(["a", "b", "c"]));
    await user.click(all);
    expect(onSelectedChange).toHaveBeenLastCalledWith(new Set(["a", "b"]));
  });

  it("has an unchecked, not mixed, header box over an empty list", () => {
    render(<Invoices rows={[]} />);
    expect(screen.getByRole("checkbox", { name: "Select all invoices" })).toHaveAttribute(
      "aria-checked",
      "false",
    );
  });

  it("lets the caller hold the selection", async () => {
    const user = userEvent.setup();
    const onSelectedChange = vi.fn();
    function Held({ selected }: { selected: ReadonlySet<string> }) {
      const selection = useRowSelection(["a", "b"], { selected, onSelectedChange });
      return (
        <Table aria-label="Held">
          <TableBody>
            <TableRow selected={selection.isSelected("a")}>
              <TableSelectCell
                checked={selection.isSelected("a")}
                onCheckedChange={(checked) => selection.toggle("a", checked)}
                label="Select a"
              />
            </TableRow>
          </TableBody>
        </Table>
      );
    }
    const { rerender } = render(<Held selected={new Set()} />);
    const box = screen.getByRole("checkbox", { name: "Select a" });
    await user.click(box);
    expect(onSelectedChange).toHaveBeenCalledWith(new Set(["a"]));
    expect(box).toHaveAttribute("aria-checked", "false");
    rerender(<Held selected={new Set(["a"])} />);
    expect(box).toHaveAttribute("aria-checked", "true");
  });

  it("starts from defaultSelected and can be cleared", async () => {
    const user = userEvent.setup();
    function Example() {
      const selection = useRowSelection(["a", "b"], { defaultSelected: ["b"] });
      return (
        <>
          <output>{[...selection.selected].join(",")}</output>
          <button type="button" onClick={selection.clear}>
            Clear
          </button>
        </>
      );
    }
    render(<Example />);
    expect(screen.getByRole("status")).toHaveTextContent("b");
    await user.click(screen.getByRole("button", { name: "Clear" }));
    expect(screen.getByRole("status")).toBeEmptyDOMElement();
  });

  it("disables a row's checkbox and the header box", async () => {
    const user = userEvent.setup();
    const onChange = vi.fn();
    render(
      <Table aria-label="Locked">
        <TableHeader>
          <TableRow>
            <TableSelectHead checked={false} onCheckedChange={onChange} disabled />
          </TableRow>
        </TableHeader>
        <TableBody>
          <TableRow>
            <TableSelectCell checked={false} onCheckedChange={onChange} label="Select a" disabled />
          </TableRow>
        </TableBody>
      </Table>,
    );
    const all = screen.getByRole("checkbox", { name: "Select all rows" });
    const row = screen.getByRole("checkbox", { name: "Select a" });
    expect(all).toBeDisabled();
    expect(row).toBeDisabled();
    await user.click(all);
    await user.click(row);
    expect(onChange).not.toHaveBeenCalled();
  });
});
