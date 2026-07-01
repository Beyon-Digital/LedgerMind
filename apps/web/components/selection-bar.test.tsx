import { fireEvent, render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import {
  RowActions,
  SelectionBar,
  selectionBarVisible,
} from "./selection-bar";
import { OverlayProvider } from "./overlay-provider";
import type { CsvColumn } from "../lib/csv/export";
import { asMonetary, type MonetaryString } from "../lib/money/decimal";

/**
 * Unit tests for the Selection_Bar + Row_Actions (Requirement 10).
 *
 * Covers the visibility predicate (10.2, 10.3), Approve All / Export CSV
 * controls (10.2, 10.4), and the Row_Actions Edit → Slideover behavior (10.6).
 * The exhaustive selection-visibility + lossless-CSV property lives in task
 * 11.2.
 */

interface Row {
  description: string;
  amount: MonetaryString;
}

const columns: CsvColumn<Row>[] = [
  { header: "Description", value: (r) => r.description },
  { header: "Amount", value: (r) => r.amount },
];

const rows: Row[] = [
  { description: "One", amount: asMonetary("1200.0000") },
  { description: "Two", amount: asMonetary("450.5000") },
];

describe("selectionBarVisible", () => {
  it("is visible iff the selected count is greater than zero (Req 10.2, 10.3)", () => {
    expect(selectionBarVisible(0)).toBe(false);
    expect(selectionBarVisible(1)).toBe(true);
    expect(selectionBarVisible(5)).toBe(true);
  });
});

describe("SelectionBar", () => {
  it("renders nothing when no rows are selected (Req 10.3)", () => {
    const { container } = render(<SelectionBar selectedRows={[]} columns={columns} />);
    expect(container.querySelector("[data-selection-bar]")).toBeNull();
  });

  it("shows the count and bulk controls when rows are selected (Req 10.2)", () => {
    render(<SelectionBar selectedRows={rows} columns={columns} />);

    expect(screen.getByText("2 selected")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Approve All" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Export CSV" })).toBeInTheDocument();
  });

  it("invokes onApproveAll with the selected rows", () => {
    const onApproveAll = vi.fn();
    render(
      <SelectionBar selectedRows={rows} columns={columns} onApproveAll={onApproveAll} />,
    );

    fireEvent.click(screen.getByRole("button", { name: "Approve All" }));
    expect(onApproveAll).toHaveBeenCalledWith(rows);
  });

  it("builds a lossless CSV of the selected rows on Export CSV (Req 10.4)", () => {
    // Capture the Blob contents handed to the browser download path.
    const captured: string[] = [];
    const createObjectURL = vi.fn(() => {
      // jsdom Blob exposes text() asynchronously; read synchronously via a spy
      // on the constructor instead.
      return "blob:mock";
    });
    const originalBlob = globalThis.Blob;
    // Wrap Blob to capture the CSV string passed in.
    globalThis.Blob = class extends originalBlob {
      constructor(parts: BlobPart[], options?: BlobPropertyBag) {
        super(parts, options);
        captured.push(parts.map(String).join(""));
      }
    } as unknown as typeof Blob;

    const originalCreate = URL.createObjectURL;
    const originalRevoke = URL.revokeObjectURL;
    URL.createObjectURL = createObjectURL as unknown as typeof URL.createObjectURL;
    URL.revokeObjectURL = vi.fn();

    try {
      render(<SelectionBar selectedRows={rows} columns={columns} />);
      fireEvent.click(screen.getByRole("button", { name: "Export CSV" }));

      expect(captured).toHaveLength(1);
      const csv = captured[0];
      expect(csv).toContain("Description,Amount");
      expect(csv).toContain("One,1200.0000");
      expect(csv).toContain("Two,450.5000");
    } finally {
      globalThis.Blob = originalBlob;
      URL.createObjectURL = originalCreate;
      URL.revokeObjectURL = originalRevoke;
    }
  });
});

describe("RowActions", () => {
  function renderRow(props: React.ComponentProps<typeof RowActions>) {
    return render(
      <OverlayProvider>
        <div className="group">
          <RowActions {...props} />
        </div>
      </OverlayProvider>,
    );
  }

  it("renders Approve and Reject, and Edit only when an edit form is provided (Req 10.1)", () => {
    renderRow({ editForm: <p>Edit form body</p> });

    expect(screen.getByRole("button", { name: "Edit" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Approve" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Reject" })).toBeInTheDocument();
  });

  it("omits the Edit control when no edit form is provided", () => {
    renderRow({});
    expect(screen.queryByRole("button", { name: "Edit" })).toBeNull();
  });

  it("opens the edit form in a Slideover when Edit is activated (Req 10.6)", () => {
    renderRow({ editForm: <p>Edit form body</p> });

    fireEvent.click(screen.getByRole("button", { name: "Edit" }));

    expect(document.querySelector('[data-overlay="slideover"]')).not.toBeNull();
    expect(screen.getByText("Edit form body")).toBeInTheDocument();
  });

  it("invokes onApprove and onReject callbacks", () => {
    const onApprove = vi.fn();
    const onReject = vi.fn();
    renderRow({ onApprove, onReject });

    fireEvent.click(screen.getByRole("button", { name: "Approve" }));
    fireEvent.click(screen.getByRole("button", { name: "Reject" }));

    expect(onApprove).toHaveBeenCalledTimes(1);
    expect(onReject).toHaveBeenCalledTimes(1);
  });
});
