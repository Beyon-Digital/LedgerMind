import { cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";

import { TableCard, type DenseColumn } from "./Workbench";

interface Row {
  id: string;
  name: string;
  amount: string;
}
const ROWS: Row[] = [
  { id: "1", name: "Rent", amount: "1,200.00" },
  { id: "2", name: "Power", amount: "80.00" },
];
const COLUMNS: DenseColumn<Row>[] = [
  { label: "Name", render: (r) => r.name },
  { label: "Amount", align: "right", render: (r) => r.amount },
  { label: "", render: (r) => <button type="button">{`Pay ${r.name}`}</button> },
];
const show = (onRowClick?: (row: Row) => void) =>
  render(
    <TableCard
      title="Accruals"
      columns={COLUMNS}
      rows={ROWS}
      getKey={(r) => r.id}
      onRowClick={onRowClick}
      emptyTitle="None"
    />,
  );
afterEach(cleanup);

describe("the workbench table", () => {
  it("is a named table: headings over columns, and every value in a cell of its row", () => {
    show();
    const table = within(screen.getByRole("table", { name: "Accruals" }));
    expect(table.getAllByRole("columnheader").map((h) => h.textContent)).toEqual([
      "Name",
      "Amount",
      "",
    ]);
    const rows = table.getAllByRole("row");
    expect(rows).toHaveLength(3);
    // The phone's own label is for the eye: a reader has the heading already.
    expect(within(rows[1]!).getByRole("cell", { name: "Rent" })).toBeVisible();
    expect(within(rows[1]!).getByRole("cell", { name: "1,200.00" })).toBeVisible();
    // Nothing to open, so nothing says it opens.
    expect(table.queryByRole("button", { name: /^Open/ })).toBeNull();
  });

  it("opens a row from a button in its first cell or a click on it, once, and leaves its controls alone", async () => {
    const user = userEvent.setup();
    const open = vi.fn();
    show(open);
    // A row stays a row: it is not also a button.
    expect(screen.getAllByRole("row")).toHaveLength(3);
    await user.tab();
    expect(screen.getByRole("button", { name: "Open Rent" })).toHaveFocus();
    await user.keyboard("{Enter}");
    expect(open).toHaveBeenCalledTimes(1);
    await user.click(screen.getByText("80.00"));
    expect(open.mock.calls.map(([row]) => row.id)).toEqual(["1", "2"]);
    await user.click(screen.getByRole("button", { name: "Pay Rent" }));
    expect(open).toHaveBeenCalledTimes(2);
  });
});
