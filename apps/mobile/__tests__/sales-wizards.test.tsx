//! The invoice, payment, sales order and credit note forms as questions: their
//! order, that Back keeps what was typed, and that a mistake is shown on the
//! step it is about.

import React from "react";
import { Alert, type AlertButton } from "react-native";
import { act, fireEvent, screen, waitFor } from "@testing-library/react-native";
import { InvoiceNewScreen } from "../src/screens/money/InvoiceNewScreen";
import { ReceiptScreen } from "../src/screens/money/ReceiptScreen";
import { CreditNoteNewScreen } from "../src/screens/sales/CreditNoteNewScreen";
import { SalesOrderFormScreen } from "../src/screens/sales/SalesOrderFormScreen";
import { mountScreen, stopQueries } from "../test-support/mount";
import { StandIn, page, receipt } from "../test-support/stand-in";

const mockReplace = jest.fn();
let mockParams: Record<string, string> = {};
jest.mock("expo-router", () => ({
  useRouter: () => ({
    push: jest.fn(),
    replace: mockReplace,
    back: jest.fn(),
    canGoBack: () => true,
  }),
  useLocalSearchParams: () => mockParams,
}));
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
jest.mock("../src/lib/ui-hooks", () => ({
  ...jest.requireActual("../src/lib/ui-hooks"),
  useActiveTenant: () => "t1",
  shortDate: (iso: string) => iso,
}));
jest.mock("../src/lib/auth", () => ({ readAccessToken: () => "h.e30.s" }));
jest.mock("@react-native-async-storage/async-storage", () => ({
  getItem: async () => null,
  setItem: async () => undefined,
  removeItem: async () => undefined,
}));
jest.mock("expo-file-system/legacy", () => ({
  documentDirectory: "file:///documents/",
}));

const server = new StandIn();
const openItem = (n: number, over: Record<string, unknown> = {}) => ({
  open_item_id: `oi${n}`,
  origin_header_id: `h${n}`,
  party_id: "p1",
  book_id: "book-1",
  document_number: `INV-${n}`,
  currency: "INR",
  original_amount: "100.0000",
  posted_date: "2026-12-01",
  due_date: "2026-12-10",
  lifecycle: "OPEN",
  allocated_total: "0.0000",
  open_amount: "100.0000",
  row_version: 1,
  ...over,
});
const invoice = {
  header_id: "h1",
  kind: "INVOICE",
  status: "ISSUED",
  party_id: "p1",
  party_name: "Northstar",
  book_id: "book-1",
  document_number: "INV-1",
  temporary_ref: "D-1",
  currency: "INR",
  gross_total: "118.0000",
  memo: "",
  row_version: 3,
};

beforeEach(() => {
  mockParams = {};
  mockReplace.mockClear();
  server.sent = [];
  server.answer = () => receipt("SUCCEEDED", { result: {} });
  server.reads = {
    "context/active_primary_book": "book-1",
    "context/get_entity_profile": { functional_currency: "INR" },
    "commercial/list_contacts": page([
      { party_id: "p1", name: "Northstar", kind: "CUSTOMER", id: "p1" },
    ]),
    "commercial/list_catalog_items": page([]),
    "commercial/list_with_status": page([invoice]),
    "commercial/get_header": invoice,
    "inventory/list_warehouses": page([
      { warehouse_id: "w1", code: "MAIN", name: "Main", lifecycle: "ACTIVE" },
    ]),
    "receivables/list_open_items": page([openItem(1)]),
    "core/accounts": page([
      {
        id: "a2",
        account_number: "1000",
        account_name: "Cash",
        account_type: "ASSET",
        is_active: true,
        balance: "0.0000",
      },
    ]),
  };
  server.start();
  jest.spyOn(Alert, "alert").mockImplementation(() => {});
});
afterEach(() => {
  stopQueries();
  server.stop();
  jest.restoreAllMocks();
});

async function press(name: string | RegExp) {
  fireEvent.press(await screen.findByRole("button", { name }));
}
async function onTo(question: string) {
  await press("Continue");
  await screen.findByText(question);
}
async function back(question: string) {
  fireEvent.press(screen.getByLabelText("Back"));
  await screen.findByText(question);
}
const type = async (label: string, text: string) =>
  fireEvent.changeText(await screen.findByLabelText(label), text);

describe("a new invoice", () => {
  it("asks for the customer, the terms, the lines and a memo, and keeps them on Back", async () => {
    mountScreen(<InvoiceNewScreen />);
    await screen.findByText("Who is it for?");
    await press("Continue");
    expect(
      await screen.findByText("Choose a customer before saving."),
    ).toBeTruthy();
    await press("Customer: Choose a customer");
    fireEvent.press(await screen.findByText("Northstar"));
    expect(screen.queryByText("Choose a customer before saving.")).toBeNull();

    await onTo("What are the terms?");
    // The books' currency is filled in.
    expect(screen.getByText("INR · Indian rupee")).toBeTruthy();
    await onTo("What are you charging for?");
    await press("Continue");
    expect(await screen.findByText("Add at least one line.")).toBeTruthy();

    await press("Add line");
    await type("Description", "Consulting");
    await press("Done");
    expect(
      screen.getAllByText('Line "Consulting" needs a unit price.').length,
    ).toBeGreaterThan(0);
    await type("Quantity", "3");
    await type("Unit price (INR)", "33.3333");
    await press("Done");
    // An added line that stays blank has no row, only its sheet.
    await press("Add line");
    expect(screen.getByText("Line 2")).toBeTruthy();
    await press("Remove");
    expect(screen.getAllByText("₹99.9999").length).toBeGreaterThan(0);

    await onTo("Anything to add?");
    await type("Memo", "March");
    await onTo("All correct?");
    await back("Anything to add?");
    expect(screen.getByLabelText("Memo").props.value).toBe("March");
    await back("What are you charging for?");
    expect(screen.getByRole("button", { name: /Consulting/ })).toBeTruthy();
    await back("What are the terms?");
    await back("Who is it for?");
    expect(screen.getByLabelText("Customer: Northstar")).toBeTruthy();
    expect(server.sent).toHaveLength(0);
  });

  it("offers only a new customer when there is none", async () => {
    server.reads["commercial/list_contacts"] = page([]);
    mountScreen(<InvoiceNewScreen />);
    expect(await screen.findByText("No customers yet")).toBeTruthy();
    expect(screen.queryByText("Save draft")).toBeNull();
    expect(screen.queryByText("Continue")).toBeNull();
    await press("New customer");
    await type("Name", "Asha Rao");
    server.answer = () => receipt("SUCCEEDED", { result: { party_id: "p9" } });
    server.reads["commercial/list_contacts"] = page([
      { party_id: "p9", name: "Asha Rao", kind: "CUSTOMER", id: "p9" },
    ]);
    await press("Create customer");
    expect(await screen.findByLabelText("Customer: Asha Rao")).toBeTruthy();
    expect(server.sent[0]?.operation).toBe("commercial.party.create");
  });

  it("shows a refusal in words on the step it is about, with everything kept", async () => {
    server.answer = () => receipt("DENIED", { error_reason: "party_inactive" });
    mountScreen(<InvoiceNewScreen />);
    await press("Customer: Choose a customer");
    fireEvent.press(await screen.findByText("Northstar"));
    await onTo("What are the terms?");
    await onTo("What are you charging for?");
    await press("Add line");
    await type("Description", "Consulting");
    await type("Unit price (INR)", "100");
    await press("Done");
    await onTo("Anything to add?");
    await press("Skip");
    await press("Save draft");
    expect(await screen.findByText("That customer is inactive.")).toBeTruthy();
    expect(screen.getByText("Who is it for?")).toBeTruthy();
    expect(screen.getByLabelText("Customer: Northstar")).toBeTruthy();
  });
});

describe("a payment received", () => {
  it("asks which invoice, then what came in, and keeps both on Back", async () => {
    mountScreen(<ReceiptScreen />);
    await screen.findByText("Which invoice was paid?");
    await press("Continue");
    expect(
      await screen.findByText("Choose the invoice this payment is for."),
    ).toBeTruthy();
    fireEvent.press(screen.getByText("INV-1 · Northstar"));
    expect(screen.getByText("Still owed")).toBeTruthy();

    await onTo("What did you receive?");
    // What is owed is filled in, exactly.
    expect(screen.getByLabelText("Amount (INR)").props.value).toBe("100.0000");
    await type("Amount (INR)", "0");
    await press("Continue");
    expect(
      await screen.findByText("Amount must be greater than zero."),
    ).toBeTruthy();
    await type("Amount (INR)", "40");
    await type("Reference", "UTR9");
    await press("Received into: Choose an account");
    fireEvent.press(await screen.findByText("1000 · Cash"));
    await onTo("All correct?");
    expect(screen.getByText("₹40.00")).toBeTruthy();

    await back("What did you receive?");
    expect(screen.getByLabelText("Amount (INR)").props.value).toBe("40");
    expect(screen.getByLabelText("Reference").props.value).toBe("UTR9");
    await back("Which invoice was paid?");
    expect(
      screen.getByRole("button", { name: /INV-1/ }).props.accessibilityState
        .selected,
    ).toBe(true);
    // Pressing the same invoice again does not empty the amount.
    fireEvent.press(screen.getByText("INV-1 · Northstar"));
    await onTo("What did you receive?");
    expect(screen.getByLabelText("Amount (INR)").props.value).toBe("40");
  });

  it("starts at the money when it is opened from an invoice", async () => {
    mockParams = { openItemId: "oi1" };
    server.reads["receivables/get_open_item"] = openItem(1);
    mountScreen(<ReceiptScreen />);
    expect(await screen.findByText("What did you receive?")).toBeTruthy();
    expect(screen.getByText("₹100.00 owed on INV-1")).toBeTruthy();
    await back("Which invoice was paid?");
  });

  it("searches when there are many open invoices", async () => {
    server.reads["receivables/list_open_items"] = page(
      Array.from({ length: 8 }, (_, n) => openItem(n + 1)),
    );
    mountScreen(<ReceiptScreen />);
    await press("Invoice: Choose an invoice");
    fireEvent.press(await screen.findByText("INV-8 · Northstar"));
    expect(screen.getByLabelText("Invoice: INV-8 · Northstar")).toBeTruthy();
  });
});

describe("a sales order", () => {
  async function toTheEnd() {
    await press("Customer: Choose a customer");
    fireEvent.press(await screen.findByText("Northstar"));
    await onTo("When is it for?");
    await onTo("What are they buying?");
    await press("Add line");
    await type("Description, line 1", "Audit");
    await type("Unit price, line 1", "500");
    await press("Done");
    await onTo("Where does it ship from?");
    await press("Skip");
    await screen.findByText("Anything to add?");
    await type("Customer's reference", "PO-7");
    await onTo("All correct?");
  }

  it("asks in order and keeps what was typed on Back", async () => {
    mountScreen(<SalesOrderFormScreen />);
    await toTheEnd();
    await back("Anything to add?");
    expect(screen.getByLabelText("Customer's reference").props.value).toBe(
      "PO-7",
    );
    await back("Where does it ship from?");
    await back("What are they buying?");
    expect(screen.getByRole("button", { name: /Audit/ })).toBeTruthy();
    await back("When is it for?");
    await back("Who is it for?");
    expect(screen.getByLabelText("Customer: Northstar")).toBeTruthy();
  });

  it("does not ask about a warehouse when there is none", async () => {
    server.reads["inventory/list_warehouses"] = page([]);
    mountScreen(<SalesOrderFormScreen />);
    await waitFor(() =>
      expect(
        screen.getByRole("progressbar").props.accessibilityValue.text,
      ).toBe("Step 1 of 5"),
    );
  });

  it("goes to the lines when the server refuses one of them", async () => {
    server.answer = () =>
      receipt("DENIED", { error_reason: "catalog_item_inactive" });
    mountScreen(<SalesOrderFormScreen />);
    await toTheEnd();
    await press("Create order");
    expect(
      await screen.findByText("One of the items is inactive."),
    ).toBeTruthy();
    expect(screen.getByText("What are they buying?")).toBeTruthy();
    expect(screen.getByRole("button", { name: /Audit/ })).toBeTruthy();
  });

  it("locks its fields while a try may have been recorded, and sends the same one again", async () => {
    let lost = true;
    server.answer = () =>
      lost
        ? new TypeError("Network request failed")
        : receipt("SUCCEEDED", {
            result: { order: { sales_order_id: "so-1" } },
          });
    mountScreen(<SalesOrderFormScreen />);
    await toTheEnd();
    await press("Create order");
    await screen.findByRole("button", { name: "Try again" });
    await back("Anything to add?");
    expect(screen.getByLabelText("Customer's reference").props.editable).toBe(
      false,
    );
    await onTo("All correct?");
    lost = false;
    await press("Try again");
    await waitFor(() =>
      expect(mockReplace).toHaveBeenCalledWith("/sales/orders/so-1"),
    );
    expect(new Set(server.sent.map(({ key }) => key)).size).toBe(1);
  });
});

describe("a credit note", () => {
  it("asks which invoice, then why, and keeps the reason on Back", async () => {
    mountScreen(<CreditNoteNewScreen />);
    await screen.findByText("Which invoice are you crediting?");
    await press("Continue");
    expect((await screen.findAllByText("Choose an invoice.")).length).toBe(1);
    await press("Invoice: Choose an invoice");
    fireEvent.press(await screen.findByText("INV-1 · Northstar"));
    await onTo("Why are you crediting it?");
    expect(screen.getByText("₹118.00")).toBeTruthy();
    await type("Reason", "Wrong rate");
    await back("Which invoice are you crediting?");
    await onTo("Why are you crediting it?");
    expect(screen.getByLabelText("Reason").props.value).toBe("Wrong rate");

    // Nothing is sent before the dialog is answered.
    await waitFor(() => {
      fireEvent.press(screen.getByText("Issue credit note"));
      expect(Alert.alert).toHaveBeenCalled();
    });
    expect(server.sent).toHaveLength(0);
    const buttons = jest.mocked(Alert.alert).mock.calls[0]?.[2] as
      | AlertButton[]
      | undefined;
    act(() => buttons?.[1]?.onPress?.());
    await waitFor(() => expect(server.sent).toHaveLength(1));
    expect(server.sent[0]?.payload).toMatchObject({
      original_header_id: "h1",
      reason: "Wrong rate",
    });
  });
});
