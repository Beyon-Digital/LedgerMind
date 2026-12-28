//! The sales screens against a stand-in server: what each reads, what its
//! actions send, and that money and statuses are shown as the server said.

import React from "react";
import { Alert, type AlertButton } from "react-native";
import { act, fireEvent, screen, waitFor } from "@testing-library/react-native";
import {
  configureClientEnvironment,
  resetClientEnvironment,
} from "@finops/api-client";

import { CreditNoteNewScreen } from "../src/screens/sales/CreditNoteNewScreen";
import { PaymentsReceivedScreen } from "../src/screens/sales/PaymentsReceivedScreen";
import { QuoteScreen } from "../src/screens/sales/QuoteScreen";
import {
  CreditNotesScreen,
  QuotesScreen,
} from "../src/screens/sales/SalesDocumentsScreen";
import { SalesOrderFormScreen } from "../src/screens/sales/SalesOrderFormScreen";
import { SalesOrderScreen } from "../src/screens/sales/SalesOrderScreen";
import { SalesOrdersScreen } from "../src/screens/sales/SalesOrdersScreen";
import QuoteNewRoute from "../src/app/(app)/sales/quotes/new";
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
// The platform header is the navigator's: its actions are drawn here instead.
jest.mock("../src/components/shell", () => {
  const { Pressable } = jest.requireActual("react-native");
  return {
    ScreenShell: ({
      headerActions,
      children,
    }: {
      headerActions?: { label: string; onPress: () => void }[];
      children: React.ReactNode;
    }) => (
      <>
        {(headerActions ?? []).map((a) => (
          <Pressable
            key={a.label}
            accessibilityRole="button"
            accessibilityLabel={a.label}
            onPress={a.onPress}
          />
        ))}
        {children}
      </>
    ),
  };
});
jest.mock("../src/components/date-field", () => ({ DateField: () => null }));
jest.mock("../src/components/ask-copilot-button", () => ({
  AskCopilotButton: () => null,
}));
jest.mock("../src/lib/ui-hooks", () => ({
  useActiveTenant: () => "fixture-tenant",
  queryError: (e: Error) => e.message,
  shortDate: (iso: string) => iso,
}));
jest.mock("../src/lib/finance", () => ({
  usePrimaryBook: () => ({
    data: "book-1",
    isLoading: false,
    isError: false,
    error: null,
    refetch: jest.fn(),
  }),
}));

// ---------------------------------------------------------------------------
// stand-in server
// ---------------------------------------------------------------------------

interface Sent {
  operation: string;
  payload: Record<string, unknown>;
}

let reads: Record<string, unknown> = {};
let outcomes: Record<string, Record<string, unknown>> = {};
const sent: Sent[] = [];
const asked: URL[] = [];

const json = (body: unknown, status = 200) =>
  ({
    ok: status < 400,
    status,
    json: async () => body,
  }) as Response;

const fetchImpl = (async (input: string, init?: RequestInit) => {
  const url = new URL(input);
  const command = url.pathname.split("/api/v2/finance/commands/")[1];
  if (command) {
    const body = JSON.parse(String(init?.body));
    sent.push({ operation: command, payload: body.payload });
    return json({
      receipt: outcomes[command] ?? { state: "SUCCEEDED", result: {} },
      effects: [],
    });
  }
  asked.push(url);
  const name = url.pathname.split("/api/v2/finance/reads/")[1] ?? "";
  return name in reads
    ? json({ ok: true, data: reads[name] })
    : json({ error: { code: "RESOURCE_NOT_FOUND", reason: "none" } }, 404);
}) as unknown as typeof fetch;

const page = (items: unknown[]) => ({ items, next_cursor: null });

const query = (name: string) =>
  asked.filter((u) => u.pathname.endsWith(name)).at(-1)?.searchParams;

/** Answers the step shown and waits for the next question. */
async function onTo(question: string): Promise<void> {
  fireEvent.press(await screen.findByRole("button", { name: "Continue" }));
  await screen.findByText(question);
}

/** Answer the platform dialog with its action button. */
function agree(): void {
  const buttons = jest.mocked(Alert.alert).mock.calls.at(-1)?.[2] as
    | AlertButton[]
    | undefined;
  act(() => buttons?.[1]?.onPress?.());
}

beforeEach(() => {
  reads = {};
  outcomes = {};
  sent.length = 0;
  asked.length = 0;
  mockParams = {};
  jest.spyOn(Alert, "alert").mockImplementation(() => {});
  configureClientEnvironment({
    apiBaseUrl: "http://test.localhost",
    getAccessToken: () => null,
    getTenantId: () => "fixture-tenant",
    fetchImpl,
  });
});

afterEach(() => {
  stopQueries();
  resetClientEnvironment();
  jest.restoreAllMocks();
  jest.clearAllMocks();
});

const doc = {
  header_id: "h1",
  status: "ISSUED",
  party_id: "p1",
  party_name: "Zed Traders",
  document_number: "QT-1",
  temporary_ref: "tmp",
  issue_date: "2026-11-01",
  due_date: null,
  currency: "INR",
  gross_total: "12345678901234567890.1234",
  display_status: "ISSUED",
  outstanding_amount: null,
};

const header = (over: Record<string, unknown> = {}) => ({
  ...doc,
  kind: "QUOTE",
  book_id: "book-1",
  net_total: "100.0000",
  tax_total: "18.0000",
  gross_total: "118.0000",
  memo: "",
  row_version: 3,
  ...over,
});

// ---------------------------------------------------------------------------

describe("quotes and credit notes", () => {
  it("shows totals, tabs and each quote's status in words", async () => {
    reads["commercial/list_with_status"] = page([doc]);
    reads["commercial/status_totals"] = page([
      { currency: "INR", bucket: "ISSUED", count: 2, total: "75.0000" },
    ]);
    mountScreen(<QuotesScreen />);

    expect(await screen.findByText("Zed Traders")).toBeTruthy();
    expect(screen.getByText("Issued · 2")).toBeTruthy();
    expect(screen.getByText("₹75.00")).toBeTruthy();
    expect(
      screen.getByText("₹1,23,45,67,89,01,23,45,67,890.1234"),
    ).toBeTruthy();
    expect(query("list_with_status")?.get("kind")).toBe("QUOTE");

    fireEvent.press(screen.getByRole("tab", { name: "Issued" }));
    await waitFor(() =>
      expect(query("list_with_status")?.get("bucket")).toBe("ISSUED"),
    );
    fireEvent.press(await screen.findByText("Zed Traders"));
    expect(mockPush).toHaveBeenLastCalledWith("/sales/quotes/h1");
    fireEvent.press(screen.getByRole("button", { name: "New quote" }));
    expect(mockPush).toHaveBeenLastCalledWith("/sales/quotes/new");
  });

  it("says when there are no credit notes, and retries a failed read", async () => {
    mountScreen(<CreditNotesScreen />);
    expect(await screen.findByText("Couldn’t load credit notes")).toBeTruthy();

    reads["commercial/list_with_status"] = page([]);
    reads["commercial/status_totals"] = page([]);
    fireEvent.press(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByText("No credit notes yet")).toBeTruthy();
    expect(query("list_with_status")?.get("kind")).toBe("CREDIT_NOTE");
  });
});

describe("a quote", () => {
  beforeEach(() => {
    mockParams = { id: "h1" };
    reads["commercial/list_lines"] = page([
      {
        line_id: "l1",
        ordinal: 1,
        description: "Design sprint",
        quantity: "1",
        unit_price: "100.0000",
        gross_amount: "118.0000",
      },
    ]);
    reads["commercial/list_contacts"] = page([]);
  });

  it("converts an issued quote after a confirmation", async () => {
    reads["commercial/get_header"] = header();
    outcomes["receivables.quote.convert"] = {
      state: "SUCCEEDED",
      result: { invoice_header_id: "inv-9" },
    };
    mountScreen(<QuoteScreen />);

    fireEvent.press(
      await screen.findByRole("button", { name: "Convert to invoice" }),
    );
    expect(sent).toHaveLength(0);
    agree();
    await waitFor(() =>
      expect(mockPush).toHaveBeenCalledWith("/money/invoices/inv-9"),
    );
    expect(sent).toEqual([
      {
        operation: "receivables.quote.convert",
        payload: { quote_header_id: "h1" },
      },
    ]);
  });

  it("opens the invoice a quote already became", async () => {
    reads["commercial/get_header"] = header();
    reads["receivables/get_conversion_by_quote"] = {
      invoice_header_id: "inv-2",
    };
    mountScreen(<QuoteScreen />);
    fireEvent.press(await screen.findByText("Open invoice"));
    expect(mockPush).toHaveBeenLastCalledWith("/money/invoices/inv-2");
    expect(
      screen.queryByRole("button", { name: "Convert to invoice" }),
    ).toBeNull();
  });

  it("issues a draft, and says a refusal inline", async () => {
    reads["commercial/get_header"] = header({
      status: "DRAFT",
      document_number: null,
    });
    outcomes["commercial.document.issue"] = {
      state: "DENIED",
      error_code: "FORBIDDEN",
      error_reason: "capability:invoice:issue",
    };
    mountScreen(<QuoteScreen />);

    fireEvent.press(await screen.findByRole("button", { name: "Issue quote" }));
    agree();
    await waitFor(() =>
      expect(sent[0]?.operation).toBe("commercial.document.issue"),
    );
    expect(await screen.findByText("Your role can’t do this.")).toBeTruthy();
  });

  it("drafts a quote with the invoice form", async () => {
    mockParams = {};
    reads["commercial/list_contacts"] = page([
      { id: "c1", party_id: "p1", name: "Zed Traders" },
    ]);
    reads["context/get_entity_profile"] = { functional_currency: "INR" };
    outcomes["commercial.document.draft"] = {
      state: "SUCCEEDED",
      result: { header_id: "q-new" },
    };
    mountScreen(<QuoteNewRoute />);

    fireEvent.press(await screen.findByText("Choose a customer"));
    fireEvent.press(await screen.findByText("Zed Traders"));
    await onTo("What are the terms?");
    await onTo("What are you charging for?");
    fireEvent.press(screen.getByRole("button", { name: "Add line" }));
    fireEvent.changeText(
      await screen.findByPlaceholderText("Design sprint, March"),
      "Audit",
    );
    fireEvent.changeText(screen.getByLabelText("Unit price (INR)"), "10");
    fireEvent.press(screen.getByRole("button", { name: "Done" }));
    await onTo("Anything to add?");
    await onTo("All correct?");
    fireEvent.press(screen.getByRole("button", { name: "Save draft" }));

    await waitFor(() =>
      expect(mockReplace).toHaveBeenCalledWith("/sales/quotes/q-new"),
    );
    expect(sent[0]?.payload).toMatchObject({ kind: "QUOTE", party_id: "p1" });
  });
});

const order = {
  sales_order_id: "so1",
  order_number: "SO-000001",
  order_ref: null,
  party_id: "p1",
  customer_name: "Zed Traders",
  currency: "INR",
  order_date: "2026-11-01",
  requested_date: null,
  lifecycle: "CONFIRMED",
  reserve_stock: false,
  warehouse_name: null,
  book_id: "book-1",
  ordered_total: "500.0000",
  memo: null,
  line_count: 1,
  lines_delivered: 0,
  row_version: 2,
};

describe("sales orders", () => {
  it("lists orders with their status and delivery in words", async () => {
    reads["sales/list_orders"] = page([order]);
    reads["commercial/list_contacts"] = page([]);
    mountScreen(<SalesOrdersScreen />);

    expect(
      await screen.findByText("SO-000001 · 2026-11-01 · Nothing delivered yet"),
    ).toBeTruthy();
    expect(screen.getByText("₹500.00")).toBeTruthy();
    fireEvent.press(screen.getByRole("button", { name: "Closed" }));
    await waitFor(() =>
      expect(query("list_orders")?.get("lifecycle")).toBe("CLOSED"),
    );
    fireEvent.press(await screen.findByText("Zed Traders"));
    expect(mockPush).toHaveBeenLastCalledWith("/sales/orders/so1");
  });

  it("cancels an order nothing was delivered on, after asking", async () => {
    mockParams = { id: "so1" };
    reads["sales/get_order"] = {
      ...order,
      lines: [
        {
          sales_line_id: "sl1",
          description: "Widget",
          uom_code: null,
          ordered_qty: "5",
          unit_price: "100.0000",
          extended_amount: "500.0000",
          delivered_qty: "0",
          returned_qty: "0",
          cancelled_qty: "0",
          net_delivered: "0",
          outstanding: "5",
          invoiced_qty: "0",
          invoiceable_qty: "0",
        },
      ],
    };
    reads["sales/list_deliveries"] = page([]);
    mountScreen(<SalesOrderScreen />);

    expect(await screen.findByText("No deliveries yet")).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Draft invoice" })).toBeNull();
    fireEvent.press(screen.getByRole("button", { name: "Cancel order" }));
    expect(sent).toHaveLength(0);
    agree();
    await waitFor(() => expect(sent[0]?.operation).toBe("sales.order.cancel"));
    expect(sent[0]?.payload).toEqual({
      sales_order_id: "so1",
      expected_version: 2,
      reason: null,
    });
  });

  it("says an order is not found", async () => {
    mockParams = { id: "nope" };
    mountScreen(<SalesOrderScreen />);
    expect(await screen.findByText("Order not found")).toBeTruthy();
  });
});

const orderLine = (over: Record<string, unknown> = {}) => ({
  sales_line_id: "sl1",
  catalog_item_id: null,
  item_name: null,
  stock_linked: true,
  inv_item_id: "inv-1",
  discount_percent: "0",
  tax_code: "GST18",
  reservation_state: null,
  reserved_qty: "0",
  description: "Widget",
  uom_code: "EA",
  ordered_qty: "5",
  unit_price: "100.0000",
  extended_amount: "500.0000",
  delivered_qty: "0",
  returned_qty: "0",
  cancelled_qty: "0",
  net_delivered: "0",
  outstanding: "5",
  invoiced_qty: "0",
  invoiceable_qty: "0",
  ...over,
});

const stockSetup = () => {
  reads["commercial/list_contacts"] = page([
    { id: "c1", party_id: "p1", name: "Zed Traders" },
  ]);
  reads["commercial/list_catalog_items"] = page([]);
  reads["inventory/list_warehouses"] = page([
    { warehouse_id: "w1", code: "MAIN", name: "Main", lifecycle: "ACTIVE" },
  ]);
  reads["inventory/list_locations"] = page([]);
  reads["context/get_entity_profile"] = { functional_currency: "INR" };
  reads["inventory/stock_defaults"] = {
    accounts: {},
    costing_policy: { method: "WEIGHTED_AVERAGE" },
  };
};

describe("a sales order form", () => {
  beforeEach(stockSetup);

  it("marks what is missing, then creates a draft with exact amounts", async () => {
    outcomes["sales.order.create"] = {
      state: "SUCCEEDED",
      result: { order: { sales_order_id: "so-new" } },
    };
    mountScreen(<SalesOrderFormScreen />);

    fireEvent.press(await screen.findByRole("button", { name: "Continue" }));
    expect(await screen.findByText("Choose a customer.")).toBeTruthy();
    expect(screen.getByText("Who is it for?")).toBeTruthy();
    expect(sent).toHaveLength(0);

    fireEvent.press(screen.getByLabelText("Customer: Choose a customer"));
    fireEvent.press(await screen.findByText("Zed Traders"));
    await onTo("When is it for?");
    await onTo("What are they buying?");
    fireEvent.press(screen.getByRole("button", { name: "Continue" }));
    expect(await screen.findByText("Add at least one line.")).toBeTruthy();
    fireEvent.press(screen.getByRole("button", { name: "Add line" }));
    await screen.findByLabelText("Description, line 1");
    fireEvent.changeText(screen.getByLabelText("Description, line 1"), "Audit");
    fireEvent.changeText(screen.getByLabelText("Quantity, line 1"), "3");
    fireEvent.changeText(
      screen.getByLabelText("Unit price, line 1"),
      "12345678901.2345",
    );
    fireEvent.changeText(screen.getByLabelText("Discount, line 1"), "10");
    // The line's row, its sheet and the order total, rounded as the server
    // rounds.
    await waitFor(() =>
      expect(screen.getAllByText("₹33,33,33,33,033.3331")).toHaveLength(3),
    );
    fireEvent.press(screen.getByRole("button", { name: "Done" }));
    await onTo("Where does it ship from?");
    await onTo("Anything to add?");
    await onTo("All correct?");
    fireEvent.press(screen.getByRole("button", { name: "Create order" }));

    await waitFor(() =>
      expect(mockReplace).toHaveBeenCalledWith("/sales/orders/so-new"),
    );
    expect(sent[0]).toMatchObject({
      operation: "sales.order.create",
      payload: {
        book_id: "book-1",
        party_id: "p1",
        reserve_stock: false,
        warehouse_id: null,
        lines: [
          {
            ordered_qty: "3",
            unit_price: "12345678901.2345",
            discount_percent: "10",
          },
        ],
      },
    });
  });

  it("edits a draft at the version read, keeping its tax code", async () => {
    mockParams = { edit: "so1" };
    reads["sales/get_order"] = {
      ...order,
      lifecycle: "DRAFT",
      warehouse_id: null,
      lines: [orderLine()],
    };
    mountScreen(<SalesOrderFormScreen />);
    await screen.findByText("Who is it for?");
    await onTo("When is it for?");
    await onTo("What are they buying?");
    fireEvent.press(screen.getByRole("button", { name: /Widget/ }));
    fireEvent.changeText(await screen.findByLabelText("Quantity, line 1"), "7");
    fireEvent.press(screen.getByRole("button", { name: "Done" }));
    await onTo("Where does it ship from?");
    await onTo("Anything to add?");
    await onTo("All correct?");
    fireEvent.press(screen.getByRole("button", { name: "Save changes" }));
    await waitFor(() => expect(sent[0]?.operation).toBe("sales.order.update"));
    expect(sent[0]?.payload).toMatchObject({
      sales_order_id: "so1",
      expected_version: 2,
      lines: [{ ordered_qty: "7", tax_code: "GST18" }],
    });
  });

  it("does not edit an order that is no longer a draft", async () => {
    mockParams = { edit: "so1" };
    reads["sales/get_order"] = { ...order, lines: [orderLine()] };
    mountScreen(<SalesOrderFormScreen />);
    expect(await screen.findByText("Only a draft can be changed")).toBeTruthy();
  });
});

describe("goods on a sales order", () => {
  beforeEach(() => {
    stockSetup();
    mockParams = { id: "so1" };
  });

  it("delivers what is outstanding from the warehouse", async () => {
    reads["sales/get_order"] = {
      ...order,
      warehouse_id: null,
      lines: [orderLine()],
    };
    reads["sales/list_deliveries"] = page([]);
    outcomes["sales.delivery.record"] = {
      state: "SUCCEEDED",
      result: { delivery: { delivery_ref: "SO-1-D1" }, lines: [{}] },
    };
    mountScreen(<SalesOrderScreen />);

    fireEvent.press(
      await screen.findByRole("button", { name: "Deliver goods" }),
    );
    expect(await screen.findByLabelText("Deliver from: Main")).toBeTruthy();
    fireEvent.changeText(screen.getByLabelText("Widget (EA)"), "9");
    const send = () =>
      fireEvent.press(
        screen.getAllByRole("button", { name: "Deliver goods" }).at(-1)!,
      );
    send();
    expect(screen.getByText("Only 5 is left to deliver.")).toBeTruthy();
    expect(sent).toHaveLength(0);
    fireEvent.changeText(screen.getByLabelText("Widget (EA)"), "2.50");
    send();

    expect(
      await screen.findByText("Delivery SO-1-D1 recorded: 1 line."),
    ).toBeTruthy();
    expect(sent[0]).toMatchObject({
      operation: "sales.delivery.record",
      payload: {
        sales_order_id: "so1",
        warehouse_id: "w1",
        release_reservations: false,
        lines: [{ sales_line_id: "sl1", qty: "2.5", location_id: null }],
      },
    });
  });

  it("returns goods from a delivery after asking", async () => {
    reads["sales/get_order"] = {
      ...order,
      lifecycle: "DELIVERED",
      lines: [orderLine({ outstanding: "0", net_delivered: "5" })],
    };
    const delivery = {
      delivery_id: "d1",
      doc_kind: "DELIVERY",
      delivery_ref: "SO-1-D1",
      delivery_date: "2026-11-02",
      warehouse_name: "Main",
      line_count: 1,
      book_id: "book-1",
      returns_delivery_id: null,
      total_value: "0.0000",
    };
    reads["sales/list_deliveries"] = page([delivery]);
    reads["sales/get_delivery"] = {
      ...delivery,
      lines: [
        {
          delivery_line_id: "dl1",
          description: "Widget",
          uom_code: "EA",
          qty: "5",
          returned_qty: "1",
        },
      ],
    };
    mountScreen(<SalesOrderScreen />);

    fireEvent.press(await screen.findByText("Return goods"));
    fireEvent.changeText(await screen.findByLabelText("Widget (EA)"), "4");
    fireEvent.press(
      screen.getAllByRole("button", { name: "Return goods" }).at(-1)!,
    );
    expect(sent).toHaveLength(0);
    agree();
    await waitFor(() =>
      expect(sent[0]).toMatchObject({
        operation: "sales.delivery.return",
        payload: {
          delivery_id: "d1",
          lines: [{ delivery_line_id: "dl1", qty: "4" }],
        },
      }),
    );
  });
});

describe("payments received", () => {
  it("shows each payment and opens its contact", async () => {
    reads["settlements/list_payments"] = page([
      {
        payment_id: "pay1",
        payment_date: "2026-11-03",
        party_id: "p1",
        party_name: "Zed Traders",
        amount: "42.5000",
        currency: "INR",
        method: "BANK_TRANSFER",
        reference: "UTR9",
        status: "REVERSED",
      },
    ]);
    mountScreen(<PaymentsReceivedScreen />);

    expect(
      await screen.findByText("2026-11-03 · Bank transfer · UTR9"),
    ).toBeTruthy();
    expect(screen.getByText("₹42.50")).toBeTruthy();
    expect(screen.getByText("Reversed")).toBeTruthy();
    expect(query("list_payments")?.get("direction")).toBe("RECEIVED");
    fireEvent.press(screen.getByText("Zed Traders"));
    expect(mockPush).toHaveBeenLastCalledWith("/contacts/p1");
  });
});

describe("a new credit note", () => {
  it("needs a reason, asks, then credits the whole invoice", async () => {
    mockParams = { invoice: "h1" };
    reads["commercial/list_with_status"] = page([doc]);
    reads["commercial/get_header"] = header({
      kind: "INVOICE",
      document_number: "INV-1",
    });
    outcomes["commercial.document.correct"] = {
      state: "SUCCEEDED",
      result: { correction_header_id: "cn1", document_number: "CN-1" },
    };
    mountScreen(<CreditNoteNewScreen />);

    const submit = await screen.findByRole("button", {
      name: "Issue credit note",
    });
    await waitFor(() => expect(query("get_header")).toBeTruthy());
    await screen.findByText(/QT-1 · Zed Traders/);
    fireEvent.press(submit);
    expect(
      screen.getByText("Say why you are crediting this invoice."),
    ).toBeTruthy();
    expect(Alert.alert).not.toHaveBeenCalled();

    fireEvent.changeText(screen.getByLabelText("Reason"), "Wrong rate");
    fireEvent.press(submit);
    agree();
    expect(await screen.findByText("Credit note CN-1 issued")).toBeTruthy();
    expect(sent[0]?.payload).toMatchObject({
      original_header_id: "h1",
      expected_original_version: 3,
      correction_kind: "CREDIT_NOTE",
      reason: "Wrong rate",
    });
    expect(sent[0]?.payload).not.toHaveProperty("lines");
    fireEvent.press(screen.getByRole("button", { name: "View credit note" }));
    expect(mockReplace).toHaveBeenCalledWith("/money/invoices/cn1");
  });
});
