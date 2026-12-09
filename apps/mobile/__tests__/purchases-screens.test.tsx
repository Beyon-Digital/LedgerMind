//! The purchases screens: a bill entered by hand, one purchase order, payments
//! made and vendor credits, plus the links into them from Bills, Pay bills and
//! Purchase orders.

import React from "react";
import { Alert } from "react-native";
import { fireEvent, screen, waitFor } from "@testing-library/react-native";
import {
  financeV2Api,
  requestJson,
  type ExecutionResult,
} from "@finops/api-client";

import { getCapabilityScope } from "../src/lib/preferences";
import { getDocumentHeader } from "../src/screens/money/api";
import { BillsScreen } from "../src/screens/money-out/BillsScreen";
import { PaymentsScreen } from "../src/screens/payments/PaymentsScreen";
import { ProcurementScreen } from "../src/screens/procurement/ProcurementScreen";
import { BillNewScreen } from "../src/screens/purchases/BillNewScreen";
import { PaymentsMadeScreen } from "../src/screens/purchases/PaymentsMadeScreen";
import { PurchaseOrderNewScreen } from "../src/screens/purchases/PurchaseOrderNewScreen";
import { PurchaseOrderScreen } from "../src/screens/purchases/PurchaseOrderScreen";
import { VendorCreditNewScreen } from "../src/screens/purchases/VendorCreditNewScreen";
import { VendorCreditsScreen } from "../src/screens/purchases/VendorCreditsScreen";
import { mountScreen, stopQueries } from "../test-support/mount";

const mockPush = jest.fn();
const mockReplace = jest.fn();
let mockParams: Record<string, string> = {};
jest.mock("expo-router", () => ({
  useRouter: () => ({
    push: mockPush,
    replace: mockReplace,
    back: jest.fn(),
    canGoBack: () => true,
  }),
  useLocalSearchParams: () => mockParams,
}));
jest.mock("@finops/api-client", () => ({
  ...jest.requireActual("@finops/api-client"),
  requestJson: jest.fn(),
}));
jest.mock("../src/components/shell", () => {
  const { Pressable, Text, View } = jest.requireActual("react-native");
  return {
    ScreenShell: ({
      children,
      headerAction,
      headerActions,
    }: {
      children: React.ReactNode;
      headerAction?: { label: string; onPress: () => void };
      headerActions?: { label: string; onPress: () => void }[];
    }) => (
      <View>
        {[
          ...(headerActions ?? []),
          ...(headerAction ? [headerAction] : []),
        ].map((action) => (
          <Pressable
            key={action.label}
            accessibilityRole="button"
            accessibilityLabel={action.label}
            onPress={action.onPress}
          >
            <Text>{`header:${action.label}`}</Text>
          </Pressable>
        ))}
        {children}
      </View>
    ),
  };
});
jest.mock("../src/components/date-field", () => {
  const { TextInput } = jest.requireActual("react-native");
  return {
    DateField: ({
      value,
      onChange,
    }: {
      value: string;
      onChange: (iso: string) => void;
    }) => (
      <TextInput
        accessibilityLabel="date"
        value={value}
        onChangeText={onChange}
      />
    ),
  };
});
jest.mock("../src/lib/ui-hooks", () => ({
  useActiveTenant: () => "fixture-tenant",
  queryError: (e: Error) => e.message,
  shortDate: (iso: string) => iso,
}));
jest.mock("../src/lib/finance", () => ({
  usePrimaryBook: () => ({ data: "book-1", isLoading: false }),
  listBookAccounts: jest.fn(async () => [
    {
      id: "acc-office",
      account_number: "5000",
      account_name: "Office supplies",
      account_type: "Expense",
      is_active: true,
      balance: "0.0000",
    },
    {
      id: "acc-grni",
      account_number: "2100",
      account_name: "GRNI",
      account_type: "Liability",
      is_active: true,
      balance: "0.0000",
    },
  ]),
}));
jest.mock("../src/lib/preferences", () => ({
  getPreferences: jest.fn(async () => ({ base_currency: "INR" })),
  getCapabilityScope: jest.fn(),
}));
jest.mock("../src/screens/money/api", () => ({
  ...jest.requireActual("../src/screens/money/api"),
  listCommercialContacts: jest.fn(async () => [
    { id: "c1", party_id: "party-acme", name: "Acme Supplies" },
  ]),
  getDocumentHeader: jest.fn(),
}));
jest.mock("../src/screens/money/StatusDocumentList", () => ({
  ...jest.requireActual("../src/screens/money/StatusDocumentList"),
  StatusDocumentList: () => null,
}));

/** What each read answers, by its path under `/reads/`. */
let reads: Record<string, unknown> = {};
const requested: string[] = [];

const scope = (capabilities: string[]) =>
  jest.mocked(getCapabilityScope).mockResolvedValue({
    granted_capabilities: capabilities,
  } as never);

beforeEach(() => {
  mockParams = {};
  requested.length = 0;
  reads = {};
  jest.mocked(requestJson).mockImplementation(async (url: string) => {
    requested.push(url);
    const path = url.split("/reads/")[1]?.split("?")[0] ?? url;
    const data = reads[path] ?? { items: [], next_cursor: null };
    if (data instanceof Error) throw data;
    return { ok: true, data } as never;
  });
  scope(["bill:draft", "bill:approve", "bill:post"]);
  jest.spyOn(Alert, "alert").mockImplementation((_title, _message, buttons) => {
    buttons?.[1]?.onPress?.();
  });
});

afterEach(() => {
  stopQueries();
  jest.restoreAllMocks();
  jest.clearAllMocks();
});

const answer = (result: Record<string, unknown> = {}, over = {}) =>
  ({
    receipt: { state: "SUCCEEDED", result, ...over },
    effects: [],
  }) as unknown as ExecutionResult;

const press = (name: string) =>
  fireEvent.press(screen.getByRole("button", { name }));

async function fillBill() {
  await screen.findByLabelText("Vendor: Choose a vendor");
  fireEvent.press(screen.getByLabelText("Vendor: Choose a vendor"));
  fireEvent.press(await screen.findByText("Acme Supplies"));
  fireEvent.changeText(
    screen.getByLabelText("Vendor invoice number"),
    "INV-77",
  );
  fireEvent.changeText(screen.getAllByLabelText("date")[0]!, "2026-12-01");
  fireEvent.changeText(screen.getByLabelText("Description, line 1"), "Paper");
  fireEvent.changeText(
    screen.getByLabelText("Unit price, line 1"),
    "12345678901.2345",
  );
}

describe("a bill entered by hand", () => {
  it("marks what is missing and sends nothing", async () => {
    const command = jest.spyOn(financeV2Api, "commandWithRecovery");
    mountScreen(<BillNewScreen />);
    await screen.findByLabelText("Vendor: Choose a vendor");
    press("Save");
    expect(
      screen.getByText("Choose the vendor this bill is from."),
    ).toBeTruthy();
    expect(screen.getByText("Enter the unit price.")).toBeTruthy();
    expect(command).not.toHaveBeenCalled();
  });

  it("drafts then registers, with the typed amount as text", async () => {
    const command = jest
      .spyOn(financeV2Api, "commandWithRecovery")
      .mockResolvedValueOnce(answer({ header_id: "h1" }))
      .mockResolvedValueOnce(answer({ bill: { bill_id: "b1" } }));
    mountScreen(<BillNewScreen />);
    await fillBill();
    press("Save");
    await waitFor(() =>
      expect(mockReplace).toHaveBeenCalledWith("/money/bills/b1"),
    );
    expect(command.mock.calls[0]![0]).toBe("commercial.document.draft");
    expect(command.mock.calls[0]![1]).toMatchObject({
      kind: "BILL",
      party_id: "party-acme",
      currency: "INR",
      lines: [{ quantity: "1", unit_price: "12345678901.2345" }],
    });
    expect(command.mock.calls[1]![0]).toBe("payables.bill.register");
  });

  it("keeps the draft when registering is refused and retries that step", async () => {
    const command = jest
      .spyOn(financeV2Api, "commandWithRecovery")
      .mockResolvedValueOnce(answer({ header_id: "h1" }))
      .mockResolvedValueOnce(
        answer({}, { state: "FAILED", error_reason: "period closed" }),
      )
      .mockResolvedValueOnce(
        answer({ bill: { bill_id: "b1", duplicate_state: "SUSPECT" } }),
      );
    mountScreen(<BillNewScreen />);
    await fillBill();
    press("Save");
    await screen.findByText(
      "Your draft is saved, but the bill isn't registered yet. period closed",
    );
    press("Try again");
    await waitFor(() =>
      expect(mockReplace).toHaveBeenCalledWith("/money/bills/b1/duplicate"),
    );
    expect(command.mock.calls.map((c) => c[0])).toEqual([
      "commercial.document.draft",
      "payables.bill.register",
      "payables.bill.register",
    ]);
  });

  it("offers approval only to a person who may do every step", async () => {
    scope(["bill:draft"]);
    mountScreen(<BillNewScreen />);
    await screen.findByLabelText("Vendor: Choose a vendor");
    expect(
      screen.queryByRole("button", { name: "Save and approve" }),
    ).toBeNull();
  });

  it("fills itself in from a purchase order", async () => {
    mockParams = { po: "po-1" };
    reads["procurement/list_pos"] = { items: [order()] };
    reads["procurement/list_po_lines"] = {
      items: [line({ net_received: "4", billed_qty: "1" })],
    };
    reads["inventory/stock_defaults"] = {
      accounts: { grni: null, stock_adjustment: null },
      costing_policy: null,
    };
    mountScreen(<BillNewScreen />);
    await screen.findByDisplayValue("Cartons");
    expect(screen.getByDisplayValue("3")).toBeTruthy();
    expect(screen.getByDisplayValue("25.0000")).toBeTruthy();
  });
});

function order(over: Record<string, unknown> = {}) {
  return {
    po_id: "po-1",
    po_ref: "PO-9",
    party_id: "party-acme",
    vendor_name: "Acme Supplies",
    currency: "INR",
    committed_total: "250.0000",
    lifecycle: "SUBMITTED",
    billing_state: "NONE",
    book_id: "book-1",
    line_count: 1,
    lines_received: 0,
    created_at: "2026-12-01T00:00:00+00:00",
    ...over,
  };
}

function line(over: Record<string, unknown> = {}) {
  return {
    po_line_id: "l1",
    line_kind: "GOODS",
    description: "Cartons",
    catalog_item_id: null,
    stock_linked: false,
    stock_item_id: null,
    uom_code: null,
    ordered_qty: "10",
    unit_price: "25.0000",
    extended_amount: "250.0000",
    received_qty: "0",
    returned_qty: "0",
    net_received: "0",
    outstanding: "10",
    billed_qty: "0",
    cancelled_qty: "0",
    grni_qty: "0",
    account_id: "acc-office",
    account_number: "5000",
    account_name: "Office supplies",
    ...over,
  };
}

describe("a purchase order", () => {
  beforeEach(() => {
    mockParams = { id: "po-1" };
    reads["procurement/list_pos"] = { items: [order()] };
    reads["procurement/list_po_lines"] = { items: [line()] };
    reads["procurement/get_po"] = {
      events: [{ event_id: "e1", kind: "CREATED", created_at: "2026-12-01" }],
    };
  });

  it("states its status and approves after one confirmation", async () => {
    const command = jest
      .spyOn(financeV2Api, "commandWithRecovery")
      .mockResolvedValue(answer());
    mountScreen(<PurchaseOrderScreen />);
    await screen.findByText("Waiting for approval");
    expect(screen.getAllByText("₹250.00").length).toBeGreaterThan(0);
    await screen.findByText("No receipts yet.");
    press("Approve");
    await screen.findByText("Order approved.");
    expect(Alert.alert).toHaveBeenCalled();
    expect(command.mock.calls[0]![0]).toBe("procurement.po.decide");
    expect(command.mock.calls[0]![1]).toMatchObject({ decision: "APPROVE" });
  });

  it("says a refusal in words", async () => {
    jest
      .spyOn(financeV2Api, "commandWithRecovery")
      .mockResolvedValue(
        answer({}, { state: "DENIED", error_reason: "self_approval" }),
      );
    mountScreen(<PurchaseOrderScreen />);
    await screen.findByText("Waiting for approval");
    press("Approve");
    await screen.findByText(
      "You submitted this order, so someone else has to approve it.",
    );
  });

  it("receives goods against an approved order", async () => {
    reads["procurement/list_pos"] = {
      items: [order({ lifecycle: "APPROVED" })],
    };
    reads["inventory/stock_defaults"] = {
      accounts: {
        grni: {
          account_id: "a",
          account_number: "2100",
          account_name: "GRNI",
        },
        stock_adjustment: null,
      },
      costing_policy: null,
    };
    const command = jest
      .spyOn(financeV2Api, "commandWithRecovery")
      .mockResolvedValue(answer({ receipt: { lifecycle: "POSTED" } }));
    mountScreen(<PurchaseOrderScreen />);
    fireEvent.press(
      await screen.findByRole("button", { name: "Receive goods" }),
    );
    fireEvent.changeText(screen.getByLabelText("Reference"), "DN-1");
    await screen.findByLabelText("Goods received not invoiced account: GRNI");
    const buttons = screen.getAllByRole("button", { name: "Receive goods" });
    fireEvent.press(buttons[buttons.length - 1]!);
    await screen.findByText("Received DN-1.");
    expect(command.mock.calls[0]![1]).toMatchObject({
      doc_kind: "RECEIPT",
      receipt_ref: "DN-1",
      lines: [{ po_line_id: "l1", quantity: "10" }],
      grni_account_number: "2100",
      warehouse_id: null,
    });
  });

  it("offers a bill once goods have arrived", async () => {
    reads["procurement/list_pos"] = {
      items: [order({ lifecycle: "RECEIVED" })],
    };
    reads["procurement/list_po_lines"] = {
      items: [line({ net_received: "10", outstanding: "0" })],
    };
    mountScreen(<PurchaseOrderScreen />);
    fireEvent.press(
      await screen.findByRole("button", { name: "Enter a bill" }),
    );
    expect(mockPush).toHaveBeenLastCalledWith("/purchases/bills/new?po=po-1");
  });

  it("says when the order is not there", async () => {
    reads["procurement/list_pos"] = { items: [] };
    mountScreen(<PurchaseOrderScreen />);
    await screen.findByText("Order not found");
  });
});

describe("a new purchase order", () => {
  it("needs an account, then creates the whole order", async () => {
    const command = jest
      .spyOn(financeV2Api, "commandWithRecovery")
      .mockResolvedValue(answer({ po: { po_id: "po-new" } }));
    mountScreen(<PurchaseOrderNewScreen />);
    fireEvent.press(await screen.findByLabelText("Vendor: Choose a vendor"));
    fireEvent.press(await screen.findByText("Acme Supplies"));
    await screen.findByLabelText("Currency: INR");
    fireEvent.changeText(screen.getByLabelText("Your reference"), "PO-7");
    fireEvent.changeText(
      screen.getByLabelText("Description, line 1"),
      "Cartons",
    );
    fireEvent.changeText(screen.getByLabelText("Quantity, line 1"), "20");
    fireEvent.changeText(screen.getByLabelText("Unit price, line 1"), "12.5");
    press("Create order");
    expect(
      screen.getByText("Choose the account this cost belongs to."),
    ).toBeTruthy();
    expect(command).not.toHaveBeenCalled();

    fireEvent.press(
      screen.getByLabelText("Account, line 1: Choose an account"),
    );
    fireEvent.press(await screen.findByText("Office supplies"));
    press("Create order");
    await waitFor(() =>
      expect(mockReplace).toHaveBeenCalledWith("/purchases/orders/po-new"),
    );
    expect(command.mock.calls[0]![0]).toBe("procurement.po.create");
    expect(command.mock.calls[0]![1]).toMatchObject({
      book_id: "book-1",
      party_id: "party-acme",
      currency: "INR",
      po_ref: "PO-7",
      lines: [
        {
          line_kind: "GOODS",
          ordered_qty: "20",
          unit_price: "12.5",
          over_tolerance_pct: "0",
          account_id: "acc-office",
        },
      ],
    });
  });
});

describe("payments made", () => {
  it("lists payments with their exact amounts and opens the contact", async () => {
    reads["settlements/list_payments"] = {
      items: [
        {
          payment_id: "p1",
          payment_date: "2026-12-02",
          party_id: "party-acme",
          party_name: "Acme Supplies",
          amount: "1234567.8900",
          currency: "INR",
          method: "BANK_TRANSFER",
          reference: "UTR9",
          status: "REVERSED",
        },
      ],
    };
    mountScreen(<PaymentsMadeScreen />);
    await screen.findByText("Acme Supplies");
    expect(screen.getByText("₹12,34,567.89")).toBeTruthy();
    expect(screen.getByText("2026-12-02 · Bank transfer · UTR9")).toBeTruthy();
    expect(screen.getByText("Reversed")).toBeTruthy();
    expect(requested[0]).toContain("direction=MADE");
    fireEvent.press(screen.getByText("Acme Supplies"));
    expect(mockPush).toHaveBeenLastCalledWith("/contacts/party-acme");
  });

  it("is empty with the way to pay, and retries after an error", async () => {
    reads["settlements/list_payments"] = new Error("not here");
    mountScreen(<PaymentsMadeScreen />);
    await screen.findByText("not here");
    reads["settlements/list_payments"] = { items: [] };
    press("Try again");
    await screen.findByText("No payments made yet");
    // The header action and the empty state offer the same way.
    fireEvent.press(
      screen.getAllByRole("button", { name: "Pay bills" }).at(-1)!,
    );
    expect(mockPush).toHaveBeenLastCalledWith("/payments");
  });
});

const credit = {
  header_id: "h-credit",
  party_id: "party-acme",
  party_name: "Acme Supplies",
  document_number: "DBN-1",
  temporary_ref: "tmp",
  issue_date: "2026-12-03",
  due_date: null,
  currency: "INR",
  gross_total: "75.0000",
  status: "ISSUED",
  display_status: "ISSUED",
  outstanding_amount: null,
};

describe("vendor credits", () => {
  it("shows totals, each status in words, and opens a credit", async () => {
    reads["commercial/list_with_status"] = { items: [credit] };
    reads["commercial/status_totals"] = {
      items: [
        { currency: "INR", bucket: "ISSUED", count: 1, total: "75.0000" },
      ],
    };
    mountScreen(<VendorCreditsScreen />);
    await screen.findByText("Acme Supplies");
    await screen.findByText("Issued · 1 · ₹75.00");
    expect(requested.some((url) => url.includes("kind=DEBIT_NOTE"))).toBe(true);
    fireEvent.press(screen.getByText("Acme Supplies"));
    expect(mockPush).toHaveBeenLastCalledWith("/money/invoices/h-credit");
  });

  it("offers New only to a role that may add one", async () => {
    scope([]);
    mountScreen(<VendorCreditsScreen />);
    await screen.findByText("No vendor credits yet");
    expect(
      screen.queryByRole("button", { name: "New vendor credit" }),
    ).toBeNull();
  });

  it("refuses the form to a role that may not", async () => {
    scope([]);
    reads["commercial/list_with_status"] = { items: [credit] };
    mountScreen(<VendorCreditNewScreen />);
    await screen.findByText("Your role can’t add vendor credits");
  });

  it("credits the chosen bill after one confirmation", async () => {
    reads["commercial/list_with_status"] = {
      items: [{ ...credit, header_id: "h-bill", document_number: "BILL-4" }],
    };
    jest.mocked(getDocumentHeader).mockResolvedValue({
      header_id: "h-bill",
      book_id: "book-1",
      row_version: 3,
    } as never);
    const command = jest
      .spyOn(financeV2Api, "commandWithRecovery")
      .mockResolvedValue(answer({ correction_header_id: "h-credit" }));
    mountScreen(<VendorCreditNewScreen />);
    fireEvent.press(
      await screen.findByLabelText("Bill to credit: Choose a bill"),
    );
    fireEvent.press(await screen.findByText("BILL-4 · Acme Supplies"));
    fireEvent.changeText(screen.getByLabelText("Reason"), "Damaged goods");
    await waitFor(() =>
      expect(
        screen.getByRole("button", { name: "Add vendor credit" }).props
          .accessibilityState?.disabled,
      ).toBeFalsy(),
    );
    press("Add vendor credit");
    await waitFor(() =>
      expect(mockReplace).toHaveBeenCalledWith("/purchases/vendor-credits"),
    );
    expect(Alert.alert).toHaveBeenCalledWith(
      "Credit ₹75.00 against this bill?",
      "It posts to the books.",
      expect.anything(),
    );
    expect(command.mock.calls[0]![0]).toBe("commercial.document.correct");
    expect(command.mock.calls[0]![1]).toMatchObject({
      original_header_id: "h-bill",
      expected_original_version: 3,
      correction_kind: "DEBIT_NOTE",
      reason: "Damaged goods",
    });
  });
});

describe("the ways in", () => {
  it("opens a new bill from Bills", () => {
    mountScreen(<BillsScreen />);
    press("New bill");
    expect(mockPush).toHaveBeenLastCalledWith("/purchases/bills/new");
    press("Add a bill document");
    expect(mockPush).toHaveBeenLastCalledWith("/money/documents/new");
  });

  it("opens payments made from Pay bills", () => {
    jest.mocked(requestJson).mockResolvedValue({ items: [] } as never);
    mountScreen(<PaymentsScreen />);
    press("Payments made");
    expect(mockPush).toHaveBeenLastCalledWith("/purchases/payments");
  });

  it("opens an order from Purchase orders", async () => {
    reads["procurement/list_pos"] = { items: [order()] };
    mountScreen(<ProcurementScreen />);
    await screen.findByText("Waiting for approval");
    fireEvent.press(screen.getByText("Acme Supplies"));
    expect(mockPush).toHaveBeenLastCalledWith("/purchases/orders/po-1");
    press("New purchase order");
    expect(mockPush).toHaveBeenLastCalledWith("/purchases/orders/new");
  });
});
