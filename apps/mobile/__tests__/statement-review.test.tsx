import React from "react";
import { Alert, type AlertButton } from "react-native";
import { fireEvent, screen, waitFor } from "@testing-library/react-native";
import * as FileSystem from "expo-file-system/legacy";
import * as Sharing from "expo-sharing";
import {
  blankGstRecord,
  parseStatement,
  reconcileStatement,
  requestJson,
} from "@finops/api-client";
import { pickDocument, uploadDocument } from "../src/lib/documents";
import { StatementReviewNative } from "../src/screens/tax/StatementReviewNative";
import { mountScreen, stopQueries } from "../test-support/mount";
jest.mock("../src/components/shell", () => {
  const { Pressable } = jest.requireActual("react-native");
  return {
    ScreenShell: ({
      onBack,
      children,
    }: {
      onBack?: () => void;
      children: React.ReactNode;
    }) => (
      <>
        {onBack ? (
          <Pressable accessibilityLabel="Back" onPress={onBack} />
        ) : null}
        {children}
      </>
    ),
  };
});
jest.mock("../src/lib/documents", () => ({
  pickDocument: jest.fn(),
  uploadDocument: jest.fn(),
}));
jest.mock("../src/lib/ui-hooks", () => ({
  queryError: (error: Error) => error.message,
  shortDate: (iso: string) => iso,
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
const CARD =
  "Date,Description,Debit,Credit,Reference\n02/10/2026,Example Software,118.02,,INV1001";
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
  jest.mocked(FileSystem.readAsStringAsync).mockResolvedValue(CARD);
  jest.mocked(Sharing.isAvailableAsync).mockResolvedValue(true);
});
afterEach(() => {
  stopQueries();
  jest.clearAllMocks();
});
const go = async (question: string, button = "Continue") => {
  fireEvent.press(await screen.findByText(button));
  await screen.findByText(question);
};
/** Picks the file, and waits for what was picked. */
const choose = async (name: string) => {
  fireEvent.press(screen.getByText("Choose a file"));
  await screen.findByText(name);
  expect(screen.getByText("Original kept in Documents")).toBeTruthy();
};
const mount = (
  records: React.ComponentProps<typeof StatementReviewNative>["records"] = [],
) => {
  const onExit = jest.fn();
  const onBusyChange = jest.fn();
  mountScreen(
    <StatementReviewNative
      records={records}
      onExit={onExit}
      onBusyChange={onBusyChange}
    />,
  );
  return { onExit, onBusyChange };
};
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
  const { onBusyChange } = mount([invoice]);
  await choose("card.csv");
  expect(onBusyChange).toHaveBeenCalledWith(true);
  expect(onBusyChange).toHaveBeenLastCalledWith(false);
  await go("How is it laid out?");
  await go("How are dates and amounts written?");
  fireEvent.press(screen.getByText("Day / month / year"));
  await go("Which are business?");
  expect(screen.getByText("2026-10-02 · Money out")).toBeTruthy();
  expect(screen.getByText("₹118.02")).toBeTruthy();
  expect(screen.getByText("Possible match")).toBeTruthy();
  expect(screen.getByText(/Payments do not establish GST credit/)).toBeTruthy();
  fireEvent.press(screen.getByText("Example Software"));
  fireEvent.press(await screen.findByText("I checked: business use"));
  fireEvent.press(screen.getByText("INV1001"));
  fireEvent.press(screen.getByText("Done"));
  expect(screen.getByText("2026-10-02 · Money out · Business")).toBeTruthy();
  await go("Ready to share?");
  expect(screen.getByText(/Nothing is posted/)).toBeTruthy();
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
  // The whole file, to the letter: what else reads it relies on its order.
  const source = "media:11111111-1111-1111-1111-111111111111";
  const parser = {
    format: "CSV",
    source_ref: source,
    currency: "INR",
    date_order: "DMY",
    delimiter: ",",
  } as const;
  const statement = parseStatement(CARD, parser);
  expect(jest.mocked(FileSystem.writeAsStringAsync).mock.calls[0]![1]).toBe(
    JSON.stringify(
      {
        format: "ledgermind-payment-review-v1",
        notice:
          "Supporting evidence only; no posting, GST eligibility or complete statement coverage is established.",
        parser,
        source_name: "card.csv",
        statement,
        matches: reconcileStatement(statement.lines, [invoice]),
        decisions: {
          [`${source}#row=2`]: {
            purpose: "BUSINESS",
            invoice: "media:invoice#invoice=INV1001",
          },
        },
      },
      null,
      2,
    ),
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
  mount();
  await choose("card.pdf");
  await go("How is it laid out?");
  await go("How are dates and amounts written?");
  fireEvent.press(screen.getByText("Continue"));
  expect(await screen.findByText(/one clear card alert/)).toBeTruthy();
  // Whether it is a table is said on the step before, so it goes back there.
  expect(
    screen.getByLabelText("It is a table with a heading row"),
  ).toBeTruthy();
  expect(requestJson).toHaveBeenCalledWith(
    "/api/v1/media/11111111-1111-1111-1111-111111111111/extract",
    { method: "POST" },
  );
});

it("asks an OFX file for no dates or signs, since it states its own", async () => {
  jest
    .mocked(pickDocument)
    .mockResolvedValue({ uri: "file:///bank.ofx", name: "bank.ofx" });
  jest
    .mocked(FileSystem.readAsStringAsync)
    .mockResolvedValue(
      "<OFX><CURDEF>INR<BANKTRANLIST><STMTTRN><TRNTYPE>DEBIT<DTPOSTED>20261002<TRNAMT>-45.00<FITID>1<NAME>Fees</STMTTRN></BANKTRANLIST></OFX>",
    );
  mount();
  await choose("bank.ofx");
  await go("How is it laid out?");
  expect(screen.queryByLabelText(/^Separator/)).toBeNull();
  await go("Which are business?");
  expect(screen.getByText("Fees")).toBeTruthy();
});
it("asks one thing at a time and keeps the answers on the way back", async () => {
  const { onExit } = mount();
  await choose("card.csv");
  await go("How is it laid out?");
  fireEvent.press(screen.getByLabelText(/^Separator/));
  fireEvent.press(await screen.findByText("Semicolon"));
  fireEvent.press(screen.getByLabelText("Separator: Semicolon"));
  fireEvent.press(await screen.findByText("Comma"));
  await go("How are dates and amounts written?");
  fireEvent.press(screen.getByText("Day / month / year"));
  await go("Which are business?");
  fireEvent.press(screen.getByText("Example Software"));
  fireEvent.press(await screen.findByText("Personal use"));
  fireEvent.press(screen.getByText("Done"));
  fireEvent.press(screen.getByLabelText("Back"));
  expect(
    screen.getByRole("button", { name: /Day \/ month/ }).props
      .accessibilityState.selected,
  ).toBe(true);
  // Nothing about the file changed, so what was said of its payments stands.
  await go("Which are business?");
  expect(screen.getByText("2026-10-02 · Money out · Personal")).toBeTruthy();
  for (const question of [
    "How are dates and amounts written?",
    "How is it laid out?",
    "Is this the statement?",
  ]) {
    fireEvent.press(screen.getByLabelText("Back"));
    await screen.findByText(question);
  }
  // Leaving loses what was said, so it is asked first.
  const alert = jest.spyOn(Alert, "alert").mockImplementation(() => {});
  fireEvent.press(screen.getByLabelText("Back"));
  expect(onExit).not.toHaveBeenCalled();
  (alert.mock.calls[0]![2] as AlertButton[])[1]!.onPress?.();
  expect(onExit).toHaveBeenCalledTimes(1);
});
it("asks everything again for another statement chosen at the end", async () => {
  mount();
  await choose("card.csv");
  await go("How is it laid out?");
  await go("How are dates and amounts written?");
  fireEvent.press(screen.getByText("Day / month / year"));
  await go("Which are business?");
  await go("Ready to share?");
  fireEvent.press(screen.getByLabelText(/^Statement\./));
  fireEvent.press(await screen.findByText("Choose another statement"));
  await go("How is it laid out?");
  await go("How are dates and amounts written?");
  await go("Which are business?");
  expect(screen.getByText("Example Software")).toBeTruthy();
});
it("leaves at once when nothing was chosen", () => {
  const { onExit } = mount();
  fireEvent.press(screen.getByLabelText("Back"));
  expect(onExit).toHaveBeenCalledTimes(1);
});
it("shows 25 payments and says that the file has them all", async () => {
  jest
    .mocked(FileSystem.readAsStringAsync)
    .mockResolvedValue(
      [
        "Date,Description,Debit,Credit",
        ...Array.from({ length: 30 }, (_, n) => `2026-10-02,Shop ${n},1.00,`),
      ].join("\n"),
    );
  mount();
  await choose("card.csv");
  await go("How is it laid out?");
  await go("How are dates and amounts written?");
  await go("Which are business?");
  expect(screen.getByText("Shop 24")).toBeTruthy();
  expect(screen.queryByText("Shop 25")).toBeNull();
  expect(
    screen.getByText("The first 25 are shown. The shared file has all 30."),
  ).toBeTruthy();
});
it("refuses a file over 10 MB or of another kind, and stays to choose again", async () => {
  jest
    .mocked(FileSystem.getInfoAsync)
    .mockResolvedValueOnce({ exists: true, size: 10485761 } as never);
  mount();
  fireEvent.press(screen.getByText("Choose a file"));
  await screen.findByText("Choose a statement up to 10 MB for this review.");
  jest
    .mocked(pickDocument)
    .mockResolvedValue({ uri: "file:///x.docx", name: "x.docx" });
  fireEvent.press(await screen.findByText("Choose a file"));
  await screen.findByText("Choose CSV, OFX/QFX, text, PDF or XLSX.");
  expect(uploadDocument).not.toHaveBeenCalled();
});
