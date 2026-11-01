import React from "react";
import {
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react-native";
import { ThemeProvider } from "@finops/ui-native";
import * as FileSystem from "expo-file-system/legacy";
import * as Sharing from "expo-sharing";
import { blankGstRecord, requestJson } from "@finops/api-client";
import { pickDocument, uploadDocument } from "../src/lib/documents";
import { StatementReviewNative } from "../src/screens/tax/StatementReviewNative";
jest.mock("../src/lib/documents", () => ({
  pickDocument: jest.fn(),
  uploadDocument: jest.fn(),
}));
jest.mock("../src/lib/ui-hooks", () => ({
  queryError: (error: Error) => error.message,
}));
jest.mock("expo-file-system/legacy", () => ({
  cacheDirectory: "file:///cache/",
  getInfoAsync: jest.fn(),
  readAsStringAsync: jest.fn(),
  writeAsStringAsync: jest.fn(),
}));
jest.mock("expo-sharing", () => ({
  isAvailableAsync: jest.fn(),
  shareAsync: jest.fn(),
}));
jest.mock("@finops/api-client", () => ({
  ...jest.requireActual("@finops/api-client"),
  requestJson: jest.fn(),
}));
beforeEach(() => {
  jest
    .mocked(pickDocument)
    .mockResolvedValue({ uri: "file:///card.csv", name: "card.csv" });
  jest
    .mocked(uploadDocument)
    .mockResolvedValue({ id: "11111111-1111-1111-1111-111111111111" } as never);
  jest
    .mocked(FileSystem.getInfoAsync)
    .mockResolvedValue({ exists: true, size: 200 } as never);
  jest
    .mocked(FileSystem.readAsStringAsync)
    .mockResolvedValue(
      "Date,Description,Debit,Credit,Reference\n02/10/2026,Example Software,118.02,,INV1001",
    );
  jest.mocked(Sharing.isAvailableAsync).mockResolvedValue(true);
});
afterEach(() => jest.clearAllMocks());
it("imports source evidence and shares exact matching proposals without GST posting", async () => {
  const invoice = {
    ...blankGstRecord(),
    source_ref: "media:invoice",
    invoice_number: "INV1001",
    document_date: "2026-10-02",
    counterparty: "Example Software",
    taxable_amount: "100",
    cgst: "0",
    sgst: "0",
    igst: "18.02",
    cess: "0",
  };
  render(
    <ThemeProvider>
      <StatementReviewNative records={[invoice]} />
    </ThemeProvider>,
  );
  fireEvent.press(screen.getByText("Check bank or card payments"));
  fireEvent.press(screen.getByText("Choose bank or card statement"));
  await screen.findByText("card.csv · original saved");
  fireEvent.press(screen.getByText("Day / month / year"));
  fireEvent.press(screen.getByText("Find payment matches"));
  await screen.findByText("2026-10-02 · INR 118.0200");
  expect(screen.getByText("Possible invoice match")).toBeTruthy();
  fireEvent.press(screen.getByText("I checked: business use"));
  fireEvent.press(screen.getByText("Share payment review"));
  await waitFor(() => expect(Sharing.shareAsync).toHaveBeenCalled());
  expect(FileSystem.writeAsStringAsync).toHaveBeenCalledWith(
    "file:///cache/payment-evidence-review.json",
    expect.stringContaining('"amount": "118.0200"'),
  );
  expect(FileSystem.writeAsStringAsync).toHaveBeenCalledWith(
    expect.any(String),
    expect.stringContaining('"purpose": "BUSINESS"'),
  );
  expect(requestJson).not.toHaveBeenCalled();
  expect(Sharing.shareAsync).toHaveBeenCalledWith(
    "file:///cache/payment-evidence-review.json",
    { mimeType: "application/json" },
  );
});
it("extracts a PDF through media and keeps ambiguous evidence out of matches", async () => {
  jest
    .mocked(pickDocument)
    .mockResolvedValue({ uri: "file:///card.pdf", name: "card.pdf" });
  jest.mocked(requestJson).mockResolvedValue({
    extraction: {
      text: "You spent INR 10 on 2026-10-02. Available balance INR 90.",
    },
  });
  render(
    <ThemeProvider>
      <StatementReviewNative records={[]} />
    </ThemeProvider>,
  );
  fireEvent.press(screen.getByText("Check bank or card payments"));
  fireEvent.press(screen.getByText("Choose bank or card statement"));
  await screen.findByText("card.pdf · original saved");
  fireEvent.press(screen.getByText("Find payment matches"));
  expect(await screen.findByRole("alert")).toHaveTextContent(
    /one clear card alert/,
  );
  expect(requestJson).toHaveBeenCalledWith(
    "/api/v1/media/11111111-1111-1111-1111-111111111111/extract",
    { method: "POST" },
  );
});
