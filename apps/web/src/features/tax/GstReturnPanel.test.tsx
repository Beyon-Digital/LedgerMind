import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { gstApi } from "@finops/api-client";
import { accountingApi } from "../../lib/accounting-api";
import { GstReturnPanel } from "./GstReturnPanel";
const clients: QueryClient[] = [];
beforeEach(() => {
  vi.spyOn(gstApi, "draft").mockResolvedValue(null);
});
afterEach(() => {
  cleanup();
  clients.forEach((c) => c.clear());
  clients.length = 0;
  vi.restoreAllMocks();
});
function mount() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  clients.push(client);
  return render(
    <QueryClientProvider client={client}>
      <GstReturnPanel tenant="tenant-a" />
    </QueryClientProvider>,
  );
}
const STEP_ONE = { name: "Step 1 of 4 · Add records" };
function textFile(text: string, name: string, type: string): File {
  const file = new File([text], name, { type });
  Object.defineProperty(file, "text", { value: async () => text });
  return file;
}
it("offers a guided draft and never suggests an empty register is a nil return", async () => {
  mount();
  await screen.findByRole("heading", STEP_ONE);
  fireEvent.click(screen.getByRole("button", { name: "Continue" }));
  expect(screen.getByRole("heading", { name: "Step 2 of 4 · Check questions" })).toBeVisible();
  const steps = within(screen.getByRole("list", { name: "Return steps" })).getAllByRole("listitem");
  expect(steps.map((step) => step.getAttribute("aria-current"))).toEqual([
    null,
    "step",
    null,
    null,
  ]);
  fireEvent.click(screen.getByRole("button", { name: "Continue" }));
  expect(screen.getByText("Not a nil return")).toBeVisible();
  fireEvent.click(screen.getByRole("button", { name: "Continue" }));
  expect(screen.getByRole("button", { name: "Download draft working papers" })).toBeDisabled();
  expect(screen.queryByRole("button", { name: "Continue" })).not.toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Back" }));
  expect(screen.getByRole("heading", { name: "Step 3 of 4 · Review totals" })).toBeVisible();
});
it("starts with only what the first step needs", async () => {
  mount();
  await screen.findByRole("heading", STEP_ONE);
  expect(screen.getByLabelText("Business name")).toBeVisible();
  expect(screen.getByLabelText("GSTIN")).toBeVisible();
  expect(screen.getByLabelText("Add documents")).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Add manually" })).toBeEnabled();
  expect(screen.getByRole("button", { name: "Add an advance" })).toBeEnabled();
  expect(screen.queryByRole("button", { name: "Back" })).not.toBeInTheDocument();
  // Nothing to count, nothing unavailable, no second file control, no empty save state.
  for (const gone of [
    /Let’s prepare your GST/,
    /Month still open/,
    /Upload bills or statements/,
    /JSON register/,
    /Gmail/,
    /documents? added/,
    /advances? recorded/,
    /No saved draft yet/,
  ])
    expect(screen.queryByText(gone)).not.toBeInTheDocument();
  expect(document.querySelectorAll('input[type="file"]')).toHaveLength(1);
});
it("takes a bill and a JSON register through the one Add documents picker", async () => {
  const upload = vi
    .spyOn(accountingApi, "uploadMedia")
    .mockResolvedValue({ id: "11111111-1111-1111-1111-111111111111" } as never);
  mount();
  await screen.findByRole("heading", STEP_ONE);
  const picker = screen.getByLabelText("Add documents");
  fireEvent.change(picker, {
    target: { files: [textFile("pdf bytes", "bill.pdf", "application/pdf")] },
  });
  await screen.findByText("1 document");
  expect(upload).toHaveBeenCalledTimes(1);
  const register = JSON.stringify([
    {
      source_ref: "register:1",
      kind: "SALE",
      invoice_number: "INV-1",
      document_date: "2026-10-02",
      counterparty: "Example Customer",
      taxable_amount: "100.0000",
      cgst: "0.0000",
      sgst: "0.0000",
      igst: "18.0000",
      cess: "0.0000",
    },
  ]);
  fireEvent.change(picker, {
    target: { files: [textFile(register, "register.json", "application/json")] },
  });
  await screen.findByText("2 documents");
  // A register is read as records, not uploaded as a document.
  expect(upload).toHaveBeenCalledTimes(1);
  fireEvent.click(screen.getByRole("button", { name: "Continue" }));
  expect(screen.getByText(/Document 2 · Needs review/)).toBeInTheDocument();
});
it("counts advances only once there is one", async () => {
  mount();
  await screen.findByRole("heading", STEP_ONE);
  fireEvent.click(screen.getByRole("button", { name: "Add an advance" }));
  expect(await screen.findByText("1 advance")).toBeVisible();
});
it("keeps currency, reverse charge, cess, source and notes behind More details", async () => {
  mount();
  await screen.findByRole("heading", STEP_ONE);
  fireEvent.click(screen.getByRole("button", { name: "Add manually" }));
  fireEvent.click(screen.getByRole("button", { name: "Continue" }));
  fireEvent.click(screen.getByText(/Document 1 · Needs review/));
  const document1 = screen.getByText(/Document 1 · Needs review/).closest("details")!;
  for (const label of [
    "Document type",
    "Invoice number",
    "Invoice date",
    "Supplier or customer",
    "Taxable value (INR)",
    "CGST (INR)",
    "SGST (INR)",
    "IGST (INR)",
  ])
    expect(within(document1).getByLabelText(label)).toBeVisible();
  const hidden = ["Currency", "CESS (INR)", "Source reference", "Review notes"];
  for (const label of hidden) expect(within(document1).queryByLabelText(label)).toBeNull();
  expect(within(document1).queryByLabelText("Reverse charge applies")).toBeNull();
  fireEvent.click(within(document1).getByRole("button", { name: "More details" }));
  for (const label of [...hidden, "Reverse charge applies"])
    expect(within(document1).getByLabelText(label)).toBeInTheDocument();
  fireEvent.change(within(document1).getByLabelText("Currency"), { target: { value: "usd" } });
  expect(within(document1).getByLabelText("Taxable value (USD)")).toBeVisible();
  fireEvent.click(within(document1).getByRole("button", { name: "More details" }));
  fireEvent.click(within(document1).getByRole("button", { name: "More details" }));
  expect(within(document1).getByLabelText("Currency")).toHaveValue("USD");
});
it("shows load failures with a retry instead of inventing an empty draft", async () => {
  vi.mocked(gstApi.draft).mockRejectedValue(new Error("Access denied"));
  mount();
  await screen.findByText("Access denied");
  expect(screen.getByRole("button", { name: "Try again" })).toBeVisible();
  expect(screen.queryByRole("button", { name: "Save draft" })).not.toBeInTheDocument();
});
it("preserves the payload and idempotency key after a failed save", async () => {
  const save = vi.spyOn(gstApi, "save").mockRejectedValue(new Error("Connection interrupted"));
  mount();
  await screen.findByRole("heading", STEP_ONE);
  fireEvent.change(screen.getByLabelText("Business name"), {
    target: { value: "Fixture company" },
  });
  fireEvent.click(screen.getByRole("button", { name: "Save draft" }));
  await screen.findByText("Connection interrupted");
  fireEvent.click(screen.getByRole("button", { name: "Save draft" }));
  await screen.findByText("Connection interrupted");
  expect(save).toHaveBeenCalledTimes(2);
  expect(save.mock.calls[0]).toEqual(save.mock.calls[1]);
});
