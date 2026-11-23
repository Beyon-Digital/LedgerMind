import React from "react";
import { fireEvent, screen } from "@testing-library/react-native";
import type { Contact } from "@finops/api-client";

import { AskCopilotButton } from "../src/components/ask-copilot-button";
import { accountingApi } from "../src/lib/api";
import { moneyOutReads } from "../src/lib/money-out";
import { fetchBankLine, fetchMatch, sessionMatches } from "../src/lib/payments";
import { getInventoryItem } from "../src/lib/workbench";
import { BankMatchScreen } from "../src/screens/banking/BankMatchScreen";
import { ContactsScreen } from "../src/screens/contacts/ContactsScreen";
import { InventoryItemScreen } from "../src/screens/inventory/InventoryItemScreen";
import { BillReviewScreen } from "../src/screens/money-out/BillReviewScreen";
import { InvoiceDetailScreen } from "../src/screens/money/InvoiceDetailScreen";
import {
  getDocumentHeader,
  listCommercialContacts,
  listDocumentLines,
} from "../src/screens/money/api";
import { mountScreen, stopQueries } from "../test-support/mount";

const mockPush = jest.fn();
let mockParams: Record<string, string> = {};
jest.mock("expo-router", () => ({
  useRouter: () => ({
    push: mockPush,
    replace: jest.fn(),
    back: jest.fn(),
    canGoBack: () => false,
  }),
  useLocalSearchParams: () => mockParams,
}));
jest.mock("../src/components/shell", () => ({
  ScreenShell: ({ children }: { children: React.ReactNode }) => children,
}));
jest.mock("../src/components/date-field", () => ({ DateField: () => null }));
jest.mock("../src/lib/ui-hooks", () => ({
  useActiveTenant: () => "fixture-tenant",
  queryError: (e: Error) => e.message,
  shortDate: (iso: string) => iso,
}));
jest.mock("../src/lib/finance", () => ({
  usePrimaryBook: () => ({ data: "book-1" }),
  activePrimaryBookId: async () => "book-1",
}));
jest.mock("../src/lib/api", () => ({
  accountingApi: { contacts: jest.fn() },
}));
jest.mock("../src/screens/money/api", () => ({
  getDocumentHeader: jest.fn(),
  getOpenItemDetailByHeader: jest.fn(),
  getSchedule: jest.fn(),
  listCommercialContacts: jest.fn(),
  listDocumentLines: jest.fn(),
}));
jest.mock("../src/lib/workbench", () => ({
  ...jest.requireActual("../src/lib/workbench"),
  getInventoryItem: jest.fn(),
  listStockBalances: jest.fn(async () => ({ items: [] })),
  listStockMovements: jest.fn(async () => ({ items: [] })),
}));
jest.mock("../src/lib/payments", () => ({
  ...jest.requireActual("../src/lib/payments"),
  fetchBankLine: jest.fn(),
  fetchMatch: jest.fn(),
  sessionMatches: jest.fn(),
}));

afterEach(() => {
  stopQueries();
  jest.restoreAllMocks();
  jest.clearAllMocks();
  mockParams = {};
});

describe("AskCopilotButton", () => {
  it("shows nothing until the record has loaded, then opens Ask on it", () => {
    const { rerenderScreen } = mountScreen(<AskCopilotButton record={null} />);
    expect(screen.queryByText("Ask Copilot")).toBeNull();
    rerenderScreen(
      <AskCopilotButton
        record={{ kind: "invoice", id: "h1", label: "INV-1" }}
      />,
    );
    fireEvent.press(screen.getByLabelText("Ask Copilot about INV-1"));
    expect(mockPush).toHaveBeenLastCalledWith(
      "/ask?context=invoice%3Ah1&label=INV-1",
    );
  });

  it("runs what must close first, before it opens Ask", () => {
    const order: string[] = [];
    mockPush.mockImplementation(() => order.push("push"));
    mountScreen(
      <AskCopilotButton
        record={{ kind: "party", id: "p1", label: "Acme" }}
        beforeOpen={() => order.push("close")}
      />,
    );
    fireEvent.press(screen.getByLabelText("Ask Copilot about Acme"));
    expect(order).toEqual(["close", "push"]);
  });
});

describe("Ask Copilot on the record screens (requirement 9.4)", () => {
  it("invoice detail asks about the invoice by its header id and number", async () => {
    mockParams = { headerId: "hdr-1" };
    jest.mocked(getDocumentHeader).mockResolvedValue({
      status: "DRAFT",
      document_number: "INV-7",
      temporary_ref: "tmp-1",
      party_id: "p1",
      currency: "INR",
      issue_date: null,
      due_date: null,
      net_total: "100.0000",
      tax_total: "18.0000",
      gross_total: "118.0000",
      memo: null,
    } as never);
    jest.mocked(listDocumentLines).mockResolvedValue([]);
    jest.mocked(listCommercialContacts).mockResolvedValue([]);
    mountScreen(<InvoiceDetailScreen />);
    fireEvent.press(await screen.findByLabelText("Ask Copilot about INV-7"));
    expect(mockPush).toHaveBeenLastCalledWith(
      "/ask?context=invoice%3Ahdr-1&label=INV-7",
    );
  });

  it("bill detail asks about the bill by its bill id, named with its vendor", async () => {
    mockParams = { id: "bill-5" };
    jest.spyOn(moneyOutReads, "getBill").mockResolvedValue({
      bill: {
        bill_id: "bill-5",
        party_id: "v1",
        vendor_reference: "VB-9",
        document_number: null,
        lifecycle: "POSTED",
        duplicate_state: "NONE",
        evidence_id: null,
        vendor_invoice_date: "2026-11-01",
        planned_accounting_date: null,
        declared_total: "450.0000",
      },
      events: [],
    } as never);
    jest.mocked(accountingApi.contacts).mockResolvedValue({
      contacts: [{ party_id: "v1", name: "Acme Supplies" }],
    } as never);
    mountScreen(<BillReviewScreen />);
    fireEvent.press(
      await screen.findByLabelText("Ask Copilot about VB-9 from Acme Supplies"),
    );
    expect(mockPush).toHaveBeenLastCalledWith(
      "/ask?context=bill%3Abill-5&label=VB-9+from+Acme+Supplies",
    );
  });

  it("a stock item asks about the item by its id, named by its SKU and name", async () => {
    mockParams = { id: "item-3" };
    jest.mocked(getInventoryItem).mockResolvedValue({
      item_id: "item-3",
      sku: "SKU-3",
      name: "Widget",
      base_uom: "EA",
      stock_policy: "TRACKED",
      lifecycle: "ACTIVE",
      inventory_account_id: "a1",
      cogs_account_id: "a2",
      adjustment_account_id: "a3",
    } as never);
    mountScreen(<InventoryItemScreen />);
    fireEvent.press(
      await screen.findByLabelText("Ask Copilot about SKU-3 Widget"),
    );
    expect(mockPush).toHaveBeenLastCalledWith(
      "/ask?context=item%3Aitem-3&label=SKU-3+Widget",
    );
  });

  it("an unmatched bank line asks about the line, named by its description and date", async () => {
    mockParams = { session: "s1", line: "line-1" };
    jest.mocked(fetchBankLine).mockResolvedValue({
      amount: "75.0000",
      booking_date: "2026-11-02",
      description: "Rent",
      payee: null,
      reference: null,
    } as never);
    jest.mocked(sessionMatches).mockResolvedValue({ items: [] } as never);
    mountScreen(<BankMatchScreen />);
    fireEvent.press(
      await screen.findByLabelText("Ask Copilot about Rent, 2026-11-02"),
    );
    expect(mockPush).toHaveBeenLastCalledWith(
      "/ask?context=bank_line%3Aline-1&label=Rent%2C+2026-11-02",
    );
  });

  it("a match covering exactly one bank line asks about that line, and one over several asks nothing", async () => {
    mockParams = { match: "m1" };
    const match = (lefts: string[]) =>
      ({
        match_id: "m1",
        session_id: "s1",
        rule: "EXACT_AMOUNT",
        state: "PROPOSED",
        difference: "0.0000",
        policy_id: "p",
        policy_version: 1,
        row_version: 1,
        allocations: {
          allocations: [
            ...lefts.map((id) => ({
              side: "left",
              kind: "bank.statement_line",
              id,
              amount: "75.0000",
              currency: "INR",
            })),
            {
              side: "right",
              kind: "open_item",
              id: "oi-1",
              amount: "75.0000",
              currency: "INR",
            },
          ],
        },
      }) as never;
    jest.mocked(fetchMatch).mockResolvedValue(match(["line-9"]));
    const view = mountScreen(<BankMatchScreen />);
    fireEvent.press(
      await screen.findByLabelText(
        "Ask Copilot about Bank line of 75.0000 INR",
      ),
    );
    expect(mockPush).toHaveBeenLastCalledWith(
      "/ask?context=bank_line%3Aline-9&label=Bank+line+of+75.0000+INR",
    );
    view.unmount();
    stopQueries();

    jest.mocked(fetchMatch).mockResolvedValue(match(["line-1", "line-2"]));
    mountScreen(<BankMatchScreen />);
    await screen.findByText("Bank lines");
    expect(screen.queryByText("Ask Copilot")).toBeNull();
  });

  it("the contact editor asks about a customer or vendor by its party id", async () => {
    const contact = {
      id: "c1",
      party_id: "party-1",
      name: "Zed Traders",
      email: null,
      phone: null,
      notes: "",
    } as unknown as Contact;
    jest.mocked(accountingApi.contacts).mockResolvedValue({
      contacts: [
        contact,
        { ...contact, id: "c2", party_id: null, name: "Old Co" },
      ],
    } as never);
    mountScreen(
      <ContactsScreen
        kind="CUSTOMER"
        title="Customers"
        plural="Customers"
        description="People who pay you"
      />,
    );
    fireEvent.press(await screen.findByText("Zed Traders"));
    fireEvent.press(
      await screen.findByLabelText("Ask Copilot about Zed Traders"),
    );
    expect(mockPush).toHaveBeenLastCalledWith(
      "/ask?context=party%3Aparty-1&label=Zed+Traders",
    );
  });

  it("the contact editor offers nothing for a contact that was never made a party", async () => {
    jest.mocked(accountingApi.contacts).mockResolvedValue({
      contacts: [
        {
          id: "c2",
          party_id: null,
          name: "Old Co",
          email: null,
          phone: null,
          notes: "",
        },
      ],
    } as never);
    mountScreen(
      <ContactsScreen
        kind="VENDOR"
        title="Vendors"
        plural="Vendors"
        description="People you pay"
      />,
    );
    fireEvent.press(await screen.findByText("Old Co"));
    await screen.findByText("Edit vendor");
    expect(screen.queryByText("Ask Copilot")).toBeNull();
  });
});
