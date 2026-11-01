import { fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import * as client from "@finops/api-client";
import { accountingApi } from "../../lib/accounting-api";
import { StatementReview } from "./StatementReview";

afterEach(() => vi.restoreAllMocks());
const objectId = "11111111-1111-1111-1111-111111111111";
function mockUpload() {
  return vi.spyOn(accountingApi, "uploadMedia").mockResolvedValue({ id: objectId } as never);
}
function textFile(text: string, name: string): File {
  const file = new File([text], name, { type: "text/plain" });
  Object.defineProperty(file, "text", { value: async () => text });
  return file;
}
it("stores the source, requires date choices, and proposes evidence-backed matches without GST writes", async () => {
  const upload = mockUpload();
  const request = vi.spyOn(client, "requestJson");
  const invoice = {
    ...client.blankGstRecord(),
    source_ref: "media:invoice",
    invoice_number: "INV1001",
    document_date: "2026-10-02",
    counterparty: "Example Software",
    taxable_amount: "100",
    cgst: "0",
    sgst: "0",
    igst: "18.0200",
    cess: "0",
  };
  render(<StatementReview records={[invoice]} />);
  fireEvent.click(screen.getByText("Check bank or card payments"));
  fireEvent.change(screen.getByLabelText("Bank or card statement"), {
    target: {
      files: [
        textFile(
          "Date,Description,Debit,Credit,Reference\n02/10/2026,Example Software,118.02,,INV1001",
          "card.csv",
        ),
      ],
    },
  });
  await screen.findByText("card.csv · original saved");
  fireEvent.click(screen.getByRole("button", { name: "Find payment matches" }));
  expect(await screen.findByText(/Choose day\/month or month\/day/)).toBeInTheDocument();
  fireEvent.change(screen.getByLabelText("Numeric dates"), { target: { value: "DMY" } });
  fireEvent.click(screen.getByRole("button", { name: "Find payment matches" }));
  const payment = await screen.findByRole("region", { name: "Payment 1" });
  expect(within(payment).getByText("2026-10-02 · INR 118.0200 · Money out")).toBeInTheDocument();
  expect(within(payment).getByText("Possible invoice match")).toBeInTheDocument();
  fireEvent.change(within(payment).getByLabelText("Business purpose"), {
    target: { value: "BUSINESS" },
  });
  expect(upload).toHaveBeenCalledOnce();
  expect(request).not.toHaveBeenCalled();
  expect(screen.getByText(/Review choices are included in this export/)).toBeInTheDocument();
});
it("reads PDFs through the extraction envelope, and refuses a card alert with several amounts", async () => {
  mockUpload();
  const request = vi.spyOn(client, "requestJson").mockResolvedValue({
    extraction: { text: "You spent INR 10 on 2026-10-02. Available balance INR 90." },
  });
  render(<StatementReview records={[]} />);
  fireEvent.click(screen.getByText("Check bank or card payments"));
  fireEvent.change(screen.getByLabelText("Bank or card statement"), {
    target: { files: [textFile("pdf bytes", "alert.pdf")] },
  });
  await screen.findByText("alert.pdf · original saved");
  fireEvent.click(screen.getByRole("button", { name: "Find payment matches" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("one clear card alert");
  expect(request).toHaveBeenCalledWith(`/api/v1/media/${objectId}/extract`, { method: "POST" });
});
it("reconstructs XLSX sheets, retains original row references and excludes formula caches", async () => {
  mockUpload();
  vi.spyOn(client, "requestJson").mockResolvedValue({
    extraction: {
      text: "[Sheet: Payments]\nA1\tDate\nB1\tDescription\nC1\tDebit\nA4\t2026-10-02\nB4\tExample Software\nC4\t118.0200\nA5\t2026-10-03\nB5\tCached formula\nC5\t[formula: SUM(C1:C4); unverified cached value]\t999",
    },
  });
  render(<StatementReview records={[]} />);
  fireEvent.click(screen.getByText("Check bank or card payments"));
  fireEvent.change(screen.getByLabelText("Bank or card statement"), {
    target: { files: [textFile("xlsx bytes", "card.xlsx")] },
  });
  await screen.findByText("card.xlsx · original saved");
  fireEvent.click(screen.getByRole("button", { name: "Find payment matches" }));
  expect(await screen.findByRole("status")).toHaveTextContent("1 payment rows read");
  expect(screen.getByText(/row 5: formula values are unverified/)).toBeInTheDocument();
  expect(screen.getByRole("combobox", { name: "Workbook sheet" })).toHaveValue("Payments");
});
