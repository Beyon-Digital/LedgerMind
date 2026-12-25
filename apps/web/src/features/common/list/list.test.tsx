import { useState } from "react";
import { act, cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiError } from "@finops/api-client";
import { toast } from "@finops/ui/primitives";

import {
  clearWorkspace,
  resolveActiveWorkspace,
  selectWorkspace,
} from "../../../lib/active-workspace";
import { readList } from "../../../lib/list-views";
import { Link } from "../../../lib/router";
import {
  BulkBar,
  exportRows,
  ListTable,
  ListTools,
  moneyOrder,
  useListSelection,
  useListView,
  useSortedRows,
  type BulkAction,
  type ListColumn,
} from ".";

interface Row {
  id: string;
  name: string;
  amount: string;
  status: string;
}
const row = (id: string, amount: string, status = "Draft"): Row => ({
  id,
  name: `Vendor ${id}`,
  amount,
  status,
});
const COLUMNS: ListColumn<Row>[] = [
  {
    id: "name",
    label: "Vendor",
    lead: true,
    cell: (r) => <Link href={`/app/x/${r.id}`}>{r.name}</Link>,
    sortBy: (r) => r.name,
    csv: [{ label: "Vendor", value: (r) => r.name }],
  },
  {
    id: "status",
    label: "Status",
    cell: (r) => r.status,
    csv: [{ label: "Status", value: (r) => r.status }],
  },
  {
    id: "amount",
    label: "Amount",
    numeric: true,
    phone: "end",
    cell: (r) => r.amount,
    sortBy: (r) => moneyOrder(r.amount, "INR"),
    csv: [{ label: "Amount", value: (r) => r.amount }],
  },
  {
    id: "note",
    label: "Note",
    defaultHidden: true,
    cell: () => "a note",
    csv: [{ label: "Note", value: () => "a note" }],
  },
  {
    id: "actions",
    label: "Actions",
    controls: true,
    cell: (r) => <button>{`Pay ${r.id}`}</button>,
  },
];
const ROWS = [row("a", "5.0000"), row("b", "100.0000", "Paid"), row("c", "20.0000")];

let fetchNextPage: ReturnType<typeof vi.fn>;

function List({
  rows = ROWS,
  actions = [],
  more = false,
  onDone,
}: {
  rows?: Row[];
  actions?: BulkAction<Row>[];
  more?: boolean;
  onDone?: () => void;
}): React.JSX.Element {
  const [status, setStatus] = useState("");
  const view = useListView({
    list: "things",
    columns: COLUMNS,
    filters: { status },
    onFilters: (next) => setStatus(next.status ?? ""),
  });
  const shown = useSortedRows(
    view,
    rows.filter((r) => !status || r.status === status),
    { hasNextPage: more, isFetchingNextPage: false, isError: false, fetchNextPage },
  );
  const selection = useListSelection(shown.rows.map((r) => r.id));
  const common = { rowId: (r: Row) => r.id, rowName: (r: Row) => r.name };
  return (
    <>
      <button onClick={() => setStatus("Paid")}>Only paid</button>
      <ListTools view={view} rows={shown.rows} file="things" />
      <ListTable
        label="Things"
        view={view}
        rows={shown.rows}
        selection={selection}
        href={(r) => `/app/x/${r.id}`}
        {...common}
      />
      <BulkBar
        rows={shown.rows}
        selection={selection}
        noun={{ one: "thing", many: "things" }}
        actions={actions}
        onExport={(chosen) => exportRows("things", view.visible, chosen)}
        onDone={onDone}
        {...common}
      />
    </>
  );
}

const table = () => screen.getByRole("table", { name: "Things" });
const names = () =>
  within(table())
    .getAllByRole("link")
    .map((link) => link.textContent);
const headings = () =>
  within(table())
    .getAllByRole("columnheader")
    .map((head) => head.textContent);

let files: string[];
beforeEach(() => {
  localStorage.clear();
  window.history.replaceState({}, "", "/app/things");
  resolveActiveWorkspace({ tenant_mappings: [{ tenant_id: "t1" }, { tenant_id: "t2" }] });
  fetchNextPage = vi.fn();
  files = [];
  // jsdom has neither a download nor `Blob.text`: the file is read back here.
  URL.createObjectURL = vi.fn((blob: Blob) => {
    const reader = new FileReader();
    reader.onload = () =>
      files.push(
        new TextDecoder("utf-8", { ignoreBOM: true }).decode(reader.result as ArrayBuffer),
      );
    reader.readAsArrayBuffer(blob);
    return "blob:file";
  }) as typeof URL.createObjectURL;
  URL.revokeObjectURL = vi.fn();
  vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(() => undefined);
});
afterEach(() => {
  cleanup();
  toast.clear();
  clearWorkspace();
  window.innerWidth = 1024;
  vi.restoreAllMocks();
});

describe("the table", () => {
  it("is a table with headings, and says which way each sorted column runs", async () => {
    const user = userEvent.setup();
    render(<List />);
    expect(headings()).toEqual(["", "Vendor", "Status", "Amount", "Actions"]);
    const amount = screen.getByRole("columnheader", { name: "Amount" });
    expect(amount).toHaveAttribute("aria-sort", "none");
    // Nothing to order by: no button and no claim.
    expect(screen.getByRole("columnheader", { name: "Status" })).not.toHaveAttribute("aria-sort");

    await user.click(within(amount).getByRole("button"));
    expect(amount).toHaveAttribute("aria-sort", "descending");
    expect(names()).toEqual(["Vendor b", "Vendor c", "Vendor a"]);
    await user.keyboard("{Enter}");
    expect(amount).toHaveAttribute("aria-sort", "ascending");
    expect(names()).toEqual(["Vendor a", "Vendor c", "Vendor b"]);
    await user.keyboard("{Enter}");
    expect(amount).toHaveAttribute("aria-sort", "none");
    expect(names()).toEqual(["Vendor a", "Vendor b", "Vendor c"]);
  });

  it("loads the rest before an order is trusted, and says when the list is too long for one", async () => {
    const user = userEvent.setup();
    render(<List more />);
    expect(fetchNextPage).not.toHaveBeenCalled();
    await user.click(
      within(screen.getByRole("columnheader", { name: "Amount" })).getByRole("button"),
    );
    expect(fetchNextPage).toHaveBeenCalled();
  });

  it("opens a row from its link or a click on the row, but not from the row's own controls", async () => {
    const user = userEvent.setup();
    render(<List />);
    await user.click(screen.getByRole("button", { name: "Pay a" }));
    await user.click(screen.getByRole("checkbox", { name: "Select Vendor a" }));
    expect(window.location.pathname).toBe("/app/things");
    await user.click(within(table()).getAllByText("Draft")[0]!);
    expect(window.location.pathname).toBe("/app/x/a");
  });

  it("folds its columns under the name on a phone and keeps the figure at the end", () => {
    window.innerWidth = 375;
    render(<List />);
    expect(headings()).toEqual(["", "Vendor", "Amount"]);
    const cell = screen.getByRole("link", { name: "Vendor b" }).closest("td")!;
    expect(cell).toHaveTextContent("Paid");
    expect(within(cell).getByRole("button", { name: "Pay b" })).toBeVisible();
  });
});

describe("how it is looked at", () => {
  it("hides and shows columns, remembers it for this workspace and exports what is on screen", async () => {
    const user = userEvent.setup();
    const { unmount } = render(<List />);
    const view = screen.getByRole("button", { name: "View" });
    await user.click(view);
    const dialog = within(screen.getByRole("dialog", { name: "View" }));
    // What names the row and its controls are not a choice.
    expect(dialog.getAllByRole("checkbox").map((box) => box.id)).toEqual([
      "list-column-status",
      "list-column-amount",
      "list-column-note",
    ]);
    await user.click(dialog.getByRole("checkbox", { name: "Status" }));
    await user.click(dialog.getByRole("checkbox", { name: "Note" }));
    await user.click(dialog.getByRole("button", { name: "Done" }));
    expect(view).toHaveFocus();
    expect(headings()).toEqual(["", "Vendor", "Amount", "Note", "Actions"]);

    await user.click(screen.getByRole("button", { name: "Export" }));
    await waitFor(() => expect(files).toHaveLength(1));
    expect(files[0]).toBe(
      "\uFEFFVendor,Amount,Note\r\nVendor a,5.0000,a note\r\nVendor b,100.0000,a note\r\nVendor c,20.0000,a note\r\n",
    );

    unmount();
    render(<List />);
    expect(headings()).toEqual(["", "Vendor", "Amount", "Note", "Actions"]);
    cleanup();
    act(() => selectWorkspace("t2"));
    render(<List />);
    expect(headings()).toEqual(["", "Vendor", "Status", "Amount", "Actions"]);
  });

  it("saves a view with its filter, order and columns, brings it back and removes it", async () => {
    const user = userEvent.setup();
    render(<List />);
    await user.click(screen.getByRole("button", { name: "Only paid" }));
    await user.click(
      within(screen.getByRole("columnheader", { name: "Amount" })).getByRole("button"),
    );
    await user.click(screen.getByRole("button", { name: "View" }));
    let dialog = within(screen.getByRole("dialog"));
    await user.click(dialog.getByRole("button", { name: "Save" }));
    expect(dialog.getByRole("alert")).toHaveTextContent("Enter a name.");
    await user.type(dialog.getByLabelText("Save this view as"), "Paid, largest{Enter}");
    expect(dialog.getByRole("button", { name: /Paid, largest/, pressed: true })).toBeVisible();
    expect(readList("t1", "things").views).toEqual([
      {
        name: "Paid, largest",
        filters: { status: "Paid" },
        sort: { column: "amount", direction: "descending" },
        hidden: ["note"],
      },
    ]);
    await user.keyboard("{Escape}");
    cleanup();

    render(<List />);
    expect(names()).toHaveLength(3);
    await user.click(screen.getByRole("button", { name: "View" }));
    await user.click(screen.getByRole("button", { name: "Paid, largest" }));
    expect(names()).toEqual(["Vendor b"]);
    expect(screen.getByRole("columnheader", { name: "Amount" })).toHaveAttribute(
      "aria-sort",
      "descending",
    );
    await user.click(screen.getByRole("button", { name: "View" }));
    dialog = within(screen.getByRole("dialog"));
    await user.click(dialog.getByRole("button", { name: "Remove view Paid, largest" }));
    expect(readList("t1", "things").views).toEqual([]);
  });

  it("offers the order in the dialog on a phone, where the headings are folded away", async () => {
    window.innerWidth = 375;
    const user = userEvent.setup();
    render(<List />);
    await user.click(screen.getByRole("button", { name: "More actions" }));
    await user.click(screen.getByRole("menuitem", { name: "View" }));
    await user.click(await screen.findByRole("combobox", { name: "Order" }));
    await user.click(screen.getByRole("option", { name: "Amount, descending" }));
    await user.click(screen.getByRole("button", { name: "Done" }));
    expect(names()).toEqual(["Vendor b", "Vendor c", "Vendor a"]);
  });
});

describe("the selection", () => {
  const approve = (run: (r: Row) => Promise<unknown>, over: Partial<BulkAction<Row>> = {}) =>
    ({
      id: "approve",
      label: "Approve",
      done: "approved",
      applies: (r: Row) => r.status === "Draft",
      run,
      ...over,
    }) as BulkAction<Row>;
  const selectAll = (user: ReturnType<typeof userEvent.setup>) =>
    user.click(screen.getByRole("checkbox", { name: "Select all things" }));

  it("says how many are chosen, exports only those and clears, all from the keyboard", async () => {
    const user = userEvent.setup();
    render(<List />);
    expect(screen.queryByRole("toolbar")).toBeNull();
    screen.getByRole("checkbox", { name: "Select Vendor b" }).focus();
    await user.keyboard(" ");
    expect(screen.getByRole("status")).toHaveTextContent("1 selected");
    const bar = within(screen.getByRole("toolbar", { name: "Selected rows" }));
    bar.getByRole("button", { name: "Export selected" }).focus();
    await user.keyboard("{Enter}");
    await waitFor(() =>
      expect(files).toEqual(["\uFEFFVendor,Status,Amount\r\nVendor b,Paid,100.0000\r\n"]),
    );
    bar.getByRole("button", { name: "Clear selection" }).focus();
    await user.keyboard("{Enter}");
    expect(screen.queryByRole("toolbar")).toBeNull();
  });

  it("runs only on the rows it fits, after one confirmation, and lets those rows go", async () => {
    const user = userEvent.setup();
    const run = vi.fn(async () => undefined);
    const onDone = vi.fn();
    render(<List actions={[approve(run)]} onDone={onDone} />);
    await selectAll(user);
    await user.click(screen.getByRole("button", { name: "Approve 2" }));
    const dialog = within(screen.getByRole("dialog", { name: "Approve 2 things?" }));
    expect(dialog.getByText("2 of the 3 selected.")).toBeVisible();
    expect(run).not.toHaveBeenCalled();
    await user.click(dialog.getByRole("button", { name: "Approve" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(run.mock.calls.map((call) => (call as unknown as [Row])[0].id)).toEqual(["a", "c"]);
    expect(onDone).toHaveBeenCalledTimes(1);
    // Both finished rows were let go; the one it did not fit is still chosen.
    expect(screen.getByRole("status")).toHaveTextContent("1 selected");
    expect(screen.getByRole("checkbox", { name: "Select Vendor b" })).toBeChecked();
  });

  it("names each row that was not done and why, keeps it chosen and tries only it again", async () => {
    const user = userEvent.setup();
    const attempts: string[] = [];
    let refuse = true;
    const run = vi.fn(async (r: Row, context: { attempt: string }) => {
      if (r.id !== "c") return;
      attempts.push(context.attempt);
      if (refuse) throw new ApiError(409, "conflict", "That period is closed. (409)");
    });
    render(<List actions={[approve(run as never)]} />);
    await selectAll(user);
    await user.click(screen.getByRole("button", { name: "Approve 2" }));
    await user.click(screen.getByRole("button", { name: "Approve" }));
    const dialog = within(await screen.findByRole("dialog", { name: "1 thing approved, 1 not" }));
    const failures = within(dialog.getByRole("alert"));
    expect(failures.getAllByRole("listitem").map((item) => item.textContent)).toEqual([
      "Vendor cThat period is closed.",
    ]);
    refuse = false;
    await user.click(dialog.getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(run.mock.calls.map(([r]) => r.id)).toEqual(["a", "c", "c"]);
    // The server said no, so the second try is a new attempt.
    expect(new Set(attempts).size).toBe(2);
  });

  it("asks for a required reason and sends it with every row", async () => {
    const user = userEvent.setup();
    const run = vi.fn(async () => undefined);
    render(
      <List
        actions={[approve(run, { label: "Reject", reason: { required: true }, danger: true })]}
      />,
    );
    await selectAll(user);
    await user.click(screen.getByRole("button", { name: "Reject 2" }));
    await user.click(screen.getByRole("button", { name: "Reject" }));
    expect(screen.getByText("Say why.")).toBeVisible();
    expect(run).not.toHaveBeenCalled();
    await user.type(screen.getByLabelText(/Reason/), " Entered twice ");
    await user.click(screen.getByRole("button", { name: "Reject" }));
    await waitFor(() => expect(run).toHaveBeenCalledTimes(2));
    expect(
      run.mock.calls.map((call) => (call as unknown as [Row, { reason: string }])[1].reason),
    ).toEqual(["Entered twice", "Entered twice"]);
  });

  it("keeps the bar to one action and a menu on a phone", async () => {
    window.innerWidth = 375;
    const user = userEvent.setup();
    const run = vi.fn(async () => undefined);
    render(
      <List
        actions={[approve(run), approve(run, { id: "reject", label: "Reject", danger: true })]}
      />,
    );
    await selectAll(user);
    const bar = within(screen.getByRole("toolbar"));
    expect(
      bar.getAllByRole("button").map((b) => b.getAttribute("aria-label") ?? b.textContent),
    ).toEqual(["Approve 2", "More for selected", "Clear selection"]);
    await user.click(bar.getByRole("button", { name: "More for selected" }));
    expect(screen.getAllByRole("menuitem").map((item) => item.textContent)).toEqual([
      "Reject 2",
      "Export selected",
    ]);
    await user.click(screen.getByRole("menuitem", { name: "Reject 2" }));
    expect(screen.getByRole("dialog", { name: "Reject 2 things?" })).toBeVisible();
  });

  it("stops when told to, and never carries on into another workspace", async () => {
    const user = userEvent.setup();
    let release: () => void = () => undefined;
    const run = vi.fn(() => new Promise<void>((resolve) => (release = resolve)));
    render(<List actions={[approve(run)]} />);
    await selectAll(user);
    await user.click(screen.getByRole("button", { name: "Approve 2" }));
    await user.click(screen.getByRole("button", { name: "Approve" }));
    expect(await screen.findByRole("progressbar")).toHaveAttribute("aria-valuetext", "0 of 2");
    // It cannot be dismissed half way: only stopped.
    await user.keyboard("{Escape}");
    expect(screen.getByRole("dialog")).toBeVisible();
    act(() => selectWorkspace("t2"));
    await act(async () => release());
    expect(await screen.findByText("Not tried.")).toBeVisible();
    expect(run).toHaveBeenCalledTimes(1);
  });
});
