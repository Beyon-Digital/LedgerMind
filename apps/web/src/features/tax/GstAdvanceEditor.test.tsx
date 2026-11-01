import { cleanup, fireEvent, render, screen, waitFor, act } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { blankGstAdvance, blankGstRecord } from "@finops/api-client";
import { GstAdvanceAdd, GstAdvanceEditor } from "./GstAdvanceEditor";
import { accountingApi } from "../../lib/accounting-api";
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});
it("starts a separate advance with missing facts blank and unreviewed", () => {
  const change = vi.fn();
  render(<GstAdvanceAdd advances={[]} onChange={change} />);
  fireEvent.click(screen.getByRole("button", { name: "Add an advance (no invoice yet)" }));
  expect(change).toHaveBeenCalledWith([
    expect.objectContaining({
      gross_amount: "",
      taxable_amount: "",
      payment_date: "",
      counterparty: "",
      reviewed: false,
      supply_kind: "UNKNOWN",
      disposition: "UNREVIEWED",
    }),
  ]);
  expect(change.mock.calls[0]?.[0][0]).not.toHaveProperty("invoice_number");
});
it("editing received money does not fabricate taxable value and clears prior review", () => {
  const change = vi.fn();
  render(
    <GstAdvanceEditor
      advances={[{ ...blankGstAdvance(), reviewed: true, registration_status: "PENDING" }]}
      invoices={[]}
      period="2026-10"
      onChange={change}
    />,
  );
  fireEvent.click(screen.getByText(/Advance 1 · Client details needed/));
  fireEvent.change(screen.getByLabelText("Amount received"), {
    target: { value: "9007199254740993.1250" },
  });
  expect(change).toHaveBeenCalledWith([
    expect.objectContaining({
      gross_amount: "9007199254740993.1250",
      taxable_amount: "",
      cgst: "",
      sgst: "",
      igst: "",
      registration_status: "PENDING",
      reviewed: false,
    }),
  ]);
});
it("links only invoice records in the selected month without choosing one automatically", () => {
  const change = vi.fn();
  const invoice = {
    ...blankGstRecord(),
    source_ref: "media:invoice",
    kind: "SALE" as const,
    document_date: "2026-10-10",
    invoice_number: "INV-1",
    counterparty: "Fixture",
  };
  render(
    <GstAdvanceEditor
      advances={[{ ...blankGstAdvance(), disposition: "SAME_PERIOD_INVOICE" }]}
      invoices={[
        invoice,
        { ...invoice, source_ref: "media:old", document_date: "2026-09-10", invoice_number: "OLD" },
        { ...invoice, source_ref: "media:bill", kind: "PURCHASE" },
      ]}
      period="2026-10"
      onChange={change}
    />,
  );
  fireEvent.click(screen.getByText(/Advance 1 · Client details needed/));
  fireEvent.click(screen.getByText("Tax and invoice questions"));
  expect(screen.getByLabelText("Invoice that includes this advance")).toHaveValue("");
  expect(screen.queryByRole("option", { name: /OLD/ })).not.toBeInTheDocument();
  fireEvent.change(screen.getByLabelText("Invoice that includes this advance"), {
    target: { value: "media:invoice" },
  });
  expect(change).toHaveBeenCalledWith([
    expect.objectContaining({ linked_invoice_source_ref: "media:invoice", reviewed: false }),
  ]);
});
it("does not apply an evidence upload after the editor workspace unmounts", async () => {
  let resolve!: (value: Awaited<ReturnType<typeof accountingApi.uploadMedia>>) => void;
  const upload = vi.spyOn(accountingApi, "uploadMedia").mockImplementation(
    () =>
      new Promise((done) => {
        resolve = done;
      }),
  );
  const change = vi.fn();
  const busy = vi.fn();
  const view = render(
    <GstAdvanceEditor
      advances={[blankGstAdvance()]}
      invoices={[]}
      period="2026-10"
      onChange={change}
      onBusyChange={busy}
    />,
  );
  fireEvent.change(screen.getByLabelText("Attach payment evidence"), {
    target: { files: [new File(["fixture"], "payment.txt")] },
  });
  await waitFor(() => expect(upload).toHaveBeenCalledTimes(1));
  view.unmount();
  await act(async () => {
    resolve({ id: "11111111-1111-1111-1111-111111111111" } as Awaited<
      ReturnType<typeof accountingApi.uploadMedia>
    >);
  });
  expect(change).not.toHaveBeenCalled();
  expect(busy).toHaveBeenCalledWith(true);
});
it("keeps a refreshed draft when an older evidence upload completes", async () => {
  let resolve!: (value: Awaited<ReturnType<typeof accountingApi.uploadMedia>>) => void;
  vi.spyOn(accountingApi, "uploadMedia").mockImplementation(
    () =>
      new Promise((done) => {
        resolve = done;
      }),
  );
  const change = vi.fn();
  const initial = [{ ...blankGstAdvance(), counterparty: "Original client" }];
  const view = render(
    <GstAdvanceEditor advances={initial} invoices={[]} period="2026-10" onChange={change} />,
  );
  fireEvent.change(screen.getByLabelText("Attach payment evidence"), {
    target: { files: [new File(["fixture"], "payment.txt")] },
  });
  view.rerender(
    <GstAdvanceEditor
      advances={[{ ...blankGstAdvance(), counterparty: "Newer server revision" }]}
      invoices={[]}
      period="2026-10"
      onChange={change}
    />,
  );
  await act(async () => {
    resolve({ id: "11111111-1111-1111-1111-111111111111" } as Awaited<
      ReturnType<typeof accountingApi.uploadMedia>
    >);
  });
  expect(change).not.toHaveBeenCalled();
  expect(screen.getByRole("alert")).toHaveTextContent("The draft changed while attaching evidence");
});
it("shares the 100-entry limit with invoice records", () => {
  const change = vi.fn();
  render(<GstAdvanceAdd advances={[blankGstAdvance()]} recordCount={99} onChange={change} />);
  const add = screen.getByRole("button", { name: "Add an advance (no invoice yet)" });
  expect(add).toBeDisabled();
  fireEvent.click(add);
  expect(change).not.toHaveBeenCalled();
  expect(screen.getByText("This draft already has 100 invoice and advance entries.")).toBeVisible();
});
