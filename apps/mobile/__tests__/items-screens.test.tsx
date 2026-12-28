//! Items, the item editor, warehouses and turnaround, against the reads and
//! commands the web screens use.

import React from "react";
import { Alert } from "react-native";
import { act, fireEvent, screen, waitFor } from "@testing-library/react-native";
import { financeV2Api, requestJson } from "@finops/api-client";

import { ItemEditorScreen } from "../src/screens/items/ItemEditorScreen";
import { ItemsScreen } from "../src/screens/items/ItemsScreen";
import { ReorderRules } from "../src/screens/inventory/ReorderRules";
import { TurnaroundScreen } from "../src/screens/inventory/TurnaroundScreen";
import { WarehousesScreen } from "../src/screens/inventory/WarehousesScreen";
import { mountScreen, stopQueries } from "../test-support/mount";

const mockPush = jest.fn();
const mockBack = jest.fn();
let mockParams: Record<string, string> = {};
jest.mock("expo-router", () => ({
  useRouter: () => ({
    push: mockPush,
    back: mockBack,
    replace: jest.fn(),
    canGoBack: () => true,
  }),
  useLocalSearchParams: () => mockParams,
}));
jest.mock("../src/components/shell", () => {
  const { Text } = jest.requireActual("react-native");
  return {
    ScreenShell: ({
      children,
      headerActions = [],
    }: {
      children: React.ReactNode;
      headerActions?: Array<{ label: string; onPress: () => void }>;
    }) => (
      <>
        {headerActions.map((a) => (
          <Text key={a.label} onPress={a.onPress}>
            {a.label}
          </Text>
        ))}
        {children}
      </>
    ),
  };
});
jest.mock("@finops/api-client", () => ({
  ...jest.requireActual("@finops/api-client"),
  requestJson: jest.fn(),
}));
jest.mock("../src/lib/ui-hooks", () => ({
  useActiveTenant: () => "fixture-tenant",
  queryError: (e: Error) => e.message,
  shortDate: (iso: string) => iso,
}));
jest.mock("../src/lib/base-currency", () => ({
  useBaseCurrency: () => "INR",
}));
jest.mock("../src/lib/finance", () => ({
  usePrimaryBook: () => ({ data: "book-1" }),
  listBookAccounts: jest.fn(async () => []),
}));
jest.mock("../src/screens/money/api", () => ({
  listCommercialContacts: jest.fn(async () => []),
}));

const item = {
  catalog_item_id: "cat-1",
  sku: "WID-1",
  label: "Widget",
  description: "",
  item_kind: "GOOD",
  uom_code: "EA",
  status: "ACTIVE",
  row_version: 3,
  hsn_sac: "8471",
  tax_category: "goods",
  inv_item_id: "inv-1",
  stock_name: "Widget",
  prices: [{ currency: "INR", unit_price: "1500.0000" }],
};

const page = (items: unknown[]) => ({ items, next_cursor: null });

let reads: Record<string, unknown> = {};
let denied: string[] = [];
let country = "IN";
const command = jest.fn();

beforeEach(() => {
  denied = [];
  country = "IN";
  reads = {
    "commercial/list_catalog_items": page([item]),
    "inventory/list_items": page([]),
    "inventory/list_warehouses": page([
      {
        warehouse_id: "w1",
        code: "MAIN",
        name: "Main store",
        lifecycle: "ACTIVE",
        location_count: 1,
        on_hand_value: "12345678901234567890.1234",
      },
    ]),
    "inventory/list_locations": page([
      {
        location_id: "l1",
        warehouse_id: "w1",
        code: "DEFAULT",
        is_default: true,
      },
    ]),
    "inventory/stock_defaults": {
      accounts: { inventory: null, cogs: null, stock_adjustment: null },
      costing_policy: {
        method: "WEIGHTED_AVERAGE",
        effective_from: "2026-01-01",
      },
    },
  };
  jest.mocked(requestJson).mockImplementation(async (path: string) => {
    if (path.startsWith("/api/v1/preferences"))
      return { base_currency: "INR", country } as never;
    const name = path.split("?")[0]!.replace("/api/v2/finance/reads/", "");
    if (!(name in reads)) throw new Error(`no fixture for ${name}`);
    return { ok: true, data: reads[name] } as never;
  });
  jest.spyOn(financeV2Api, "capabilities").mockImplementation(
    async () =>
      ({
        ok: true,
        data: {
          operations: denied.map((operation) => ({
            operation,
            available: false,
            unavailable_reason: "missing_capability",
          })),
        },
      }) as never,
  );
  command.mockResolvedValue({
    receipt: {
      state: "SUCCEEDED",
      result: { catalog_item_id: "cat-1", row_version: 4 },
    },
  });
  jest.spyOn(financeV2Api, "commandWithRecovery").mockImplementation(command);
});

afterEach(() => {
  stopQueries();
  jest.restoreAllMocks();
  jest.clearAllMocks();
  mockParams = {};
});

describe("Items", () => {
  it("lists items with their details and opens one", async () => {
    mountScreen(<ItemsScreen />);
    fireEvent.press(await screen.findByText("Widget"));
    expect(
      screen.getByText("WID-1 · HSN 8471 · goods · In stock"),
    ).toBeTruthy();
    expect(mockPush).toHaveBeenLastCalledWith("/items/cat-1");
    fireEvent.press(screen.getByText("New item"));
    expect(mockPush).toHaveBeenLastCalledWith("/items/new");
  });

  it("offers no New item to a role that cannot save one, and says when there are none", async () => {
    denied = ["commercial.catalog.upsert"];
    reads["commercial/list_catalog_items"] = page([]);
    mountScreen(<ItemsScreen />);
    await screen.findByText("No items yet.");
    await waitFor(() =>
      expect(screen.queryByText("New item") === null).toBe(true),
    );
  });

  it("shows a failed load with a retry", async () => {
    delete reads["commercial/list_catalog_items"];
    mountScreen(<ItemsScreen />);
    await screen.findByText("Items could not be loaded");
    expect(screen.getByText("Try again")).toBeTruthy();
  });
});

describe("the item editor", () => {
  const next = async (title: string) => {
    fireEvent.press(await screen.findByText("Continue"));
    await screen.findByText(title);
  };
  const name = (code: string, called: string) => {
    fireEvent.changeText(screen.getByLabelText("Code"), code);
    fireEvent.changeText(screen.getByLabelText("Name"), called);
  };

  it("checks what is typed before it creates an item", async () => {
    mockParams = { id: "new" };
    mountScreen(<ItemEditorScreen />);
    fireEvent.press(screen.getByText("Continue"));
    expect(await screen.findByText("Enter a code for this item.")).toBeTruthy();
    expect(screen.getByText("Enter a name.")).toBeTruthy();
    expect(command).not.toHaveBeenCalled();

    name("SVC-1", "Fitting");
    await next("What does it sell for?");
    fireEvent.changeText(screen.getByLabelText("Default price (INR)"), "99.50");
    await next("How is it taxed?");
    await next("Do you keep stock of it?");
    await next("All correct?");
    expect(screen.getByText("₹99.50")).toBeTruthy();
    fireEvent.press(screen.getByText("Create item"));
    await waitFor(() => expect(mockBack).toHaveBeenCalled());
    expect(command).toHaveBeenCalledTimes(1);
    expect(command.mock.calls[0]![0]).toBe("commercial.catalog.upsert");
    expect(command.mock.calls[0]![1]).toMatchObject({
      sku: "SVC-1",
      label: "Fitting",
      item_kind: "GOOD",
      price: { currency: "INR", unit_price: "99.50" },
    });
  });

  it("asks for a unit and the accounts when stock is tracked", async () => {
    mockParams = { id: "new" };
    mountScreen(<ItemEditorScreen />);
    name("WID-2", "Gadget");
    await next("What does it sell for?");
    await next("How is it taxed?");
    await next("Do you keep stock of it?");
    expect(screen.queryByLabelText("Unit")).toBeNull();
    fireEvent(screen.getByLabelText("Track stock"), "valueChange", true);
    await screen.findByLabelText("Inventory account: Choose an account");
    // Its accounts have to be answered now.
    expect(screen.queryByText("Skip")).toBeNull();
    fireEvent.press(screen.getByText("Continue"));
    expect(await screen.findByText("Choose all three accounts.")).toBeTruthy();
    expect(
      screen.getByText(
        "Enter the unit the stock is counted in, for example EA or KG.",
      ),
    ).toBeTruthy();
    fireEvent.changeText(screen.getByLabelText("Unit"), "EA");
    // Fixing the problem leaves the field there.
    expect(screen.getByLabelText("Unit")).toBeTruthy();
    expect(command).not.toHaveBeenCalled();
  });

  it("creates the item, its stock item and the link under one attempt", async () => {
    mockParams = { id: "new" };
    const account = (id: string) => ({
      account_id: id,
      account_number: id,
      account_name: id,
    });
    reads["inventory/stock_defaults"] = {
      accounts: {
        inventory: account("a-inv"),
        cogs: account("a-cogs"),
        stock_adjustment: account("a-adj"),
      },
      costing_policy: { method: "WEIGHTED_AVERAGE", effective_from: "x" },
    };
    command.mockImplementation(async (operation: string) => ({
      receipt:
        operation === "commercial.catalog.link_stock"
          ? { state: "DENIED", error_reason: "stock_already_linked" }
          : {
              state: "SUCCEEDED",
              result: {
                catalog_item_id: "cat-1",
                row_version: 4,
                item_id: "inv-9",
              },
            },
    }));
    mountScreen(<ItemEditorScreen />);
    name("WID-2", "Gadget");
    await next("What does it sell for?");
    fireEvent.changeText(screen.getByLabelText("Unit"), "ea");
    await next("How is it taxed?");
    await next("Do you keep stock of it?");
    fireEvent(screen.getByLabelText("Track stock"), "valueChange", true);
    await screen.findByLabelText(/^Inventory account/);
    // The unit is known already.
    expect(screen.queryByLabelText("Unit")).toBeNull();
    await next("All correct?");
    fireEvent.press(screen.getByText("Create item"));
    await screen.findByText(
      "Stock item created, not linked. That stock item is already linked to another item.",
    );
    const [saved, made, linked] = command.mock.calls;
    expect(made!.slice(0, 2)).toEqual([
      "inventory.item.create",
      {
        sku: "WID-2",
        name: "Gadget",
        base_uom: "EA",
        inventory_account_id: "a-inv",
        cogs_account_id: "a-cogs",
        adjustment_account_id: "a-adj",
      },
    ]);
    expect(made![2]).toBe(`${saved![2]}-stock`);
    expect(linked![2]).toBe(`${saved![2]}-link`);

    // Only the link is left to do.
    command.mockResolvedValue({ receipt: { state: "SUCCEEDED", result: {} } });
    fireEvent.press(screen.getByText("Link to stock"));
    await waitFor(() => expect(mockBack).toHaveBeenCalled());
    expect(command).toHaveBeenCalledTimes(4);
    expect(command.mock.calls[3]![1]).toMatchObject({
      catalog_item_id: "cat-1",
      inv_item_id: "inv-9",
      expected_version: 4,
    });
  });

  it("goes back to the step a refusal is about", async () => {
    mockParams = { id: "new" };
    command.mockResolvedValue({
      receipt: { state: "DENIED", error_reason: "invalid_hsn_sac" },
    });
    mountScreen(<ItemEditorScreen />);
    name("WID-3", "Gadget");
    await next("What does it sell for?");
    await next("How is it taxed?");
    fireEvent.changeText(screen.getByLabelText("HSN code"), "8471");
    await next("Do you keep stock of it?");
    await next("All correct?");
    fireEvent.press(screen.getByText("Create item"));
    await screen.findByText("Use 4, 6 or 8 digits for the HSN or SAC code.");
    expect(screen.getByText("How is it taxed?")).toBeTruthy();
    expect(screen.getByLabelText("HSN code").props.value).toBe("8471");
  });

  it("asks for no HSN code outside India, but keeps the fields", async () => {
    mockParams = { id: "new" };
    country = "SG";
    mountScreen(<ItemEditorScreen />);
    name("WID-4", "Gadget");
    await waitFor(() =>
      expect(
        screen.getByRole("progressbar").props.accessibilityValue.text,
      ).toBe("Step 1 of 4"),
    );
    await next("What does it sell for?");
    fireEvent.press(screen.getByText("Tax"));
    fireEvent.changeText(screen.getByLabelText("HSN code"), "12");
    fireEvent.press(screen.getByText("Continue"));
    expect(await screen.findByText("Use 4, 6 or 8 digits.")).toBeTruthy();
  });

  it("offers no wizard to a role that cannot save an item", async () => {
    mockParams = { id: "new" };
    denied = ["commercial.catalog.upsert"];
    mountScreen(<ItemEditorScreen />);
    expect(await screen.findByText("Your role can't add items.")).toBeTruthy();
    expect(screen.queryByText("Continue")).toBeNull();
  });

  it("loads an item, keeps its code fixed and shows a refusal inline", async () => {
    mockParams = { id: "cat-1" };
    command.mockResolvedValue({
      receipt: { state: "DENIED", error_reason: "version_conflict" },
    });
    mountScreen(<ItemEditorScreen />);
    expect((await screen.findByLabelText("Code")).props.editable).toBe(false);
    expect(screen.getByLabelText("Default price (INR)").props.value).toBe(
      "1500",
    );
    fireEvent.press(screen.getByText("Save"));
    await screen.findByText(
      "Someone changed this record. Reload it and try again.",
    );
    expect(mockBack).not.toHaveBeenCalled();
  });
});

describe("Warehouses", () => {
  it("shows the exact value on hand and asks before deactivating", async () => {
    const alert = jest.spyOn(Alert, "alert").mockImplementation(() => {});
    mountScreen(<WarehousesScreen />);
    await screen.findByText(
      "MAIN · 1 location · On hand ₹1,23,45,67,89,01,23,45,67,890.1234",
    );
    await screen.findByText("Weighted average from 2026-01-01");
    fireEvent.press(screen.getByText("Main store"));
    fireEvent.press(screen.getByText("Deactivate"));
    expect(command).not.toHaveBeenCalled();
    expect(alert.mock.calls[0]![0]).toBe("Deactivate Main store?");
    alert.mock.calls[0]![2]![1]!.onPress!();
    await waitFor(() =>
      expect(command).toHaveBeenCalledWith(
        "inventory.warehouse.deactivate",
        { warehouse_id: "w1" },
        expect.any(String),
        {},
      ),
    );
  });

  it("creates a warehouse from the header action", async () => {
    mountScreen(<WarehousesScreen />);
    fireEvent.press(screen.getByText("New warehouse"));
    fireEvent.changeText(screen.getByLabelText("Code"), "EAST");
    fireEvent.changeText(screen.getByLabelText("Name"), "East store");
    fireEvent.press(screen.getByText("Create warehouse"));
    await waitFor(() =>
      expect(command.mock.calls[0]?.slice(0, 2)).toEqual([
        "inventory.warehouse.create",
        { code: "EAST", name: "East store" },
      ]),
    );
  });
});

describe("Turnaround", () => {
  const line = {
    item_id: "inv-1",
    sku: "WID-1",
    item_name: "Widget",
    warehouse_id: "w1",
    warehouse_name: "Main store",
    uom: "EA",
    reorder_point: "10.00000000",
    reorder_qty: "24.00000000",
    lead_time_days: 7,
    preferred_vendor_party_id: "v1",
    vendor_name: "Acme",
    on_hand: "4.00000000",
    reserved: "0.00000000",
    on_order: "0.00000000",
    open_demand: "0.00000000",
    projected: "4.00000000",
    suggested_qty: "24.00000000",
    last_price: "12.5000",
    currency: "INR",
  };

  it("lists what to reorder and drafts the order after review", async () => {
    reads["inventory/reorder_suggestions"] = {
      items: [line],
      exceptions: [],
    };
    command.mockResolvedValue({
      receipt: { state: "SUCCEEDED", result: { po: { po_id: "po-9" } } },
    });
    mountScreen(<TurnaroundScreen />);
    await screen.findByText("Order 24 EA");
    fireEvent.press(screen.getByText("Widget"));
    fireEvent.press(screen.getByText("Draft purchase order"));
    await waitFor(() =>
      expect(mockPush).toHaveBeenLastCalledWith("/purchases/orders/po-9"),
    );
    expect(command.mock.calls[0]![1]).toMatchObject({
      party_id: "v1",
      currency: "INR",
      lines: [{ ordered_qty: "24", unit_price: "12.5" }],
    });
  });

  it("says Not enough activity rather than zero", async () => {
    reads["inventory/reorder_suggestions"] = { items: [], exceptions: [] };
    reads["inventory/turnaround"] = {
      from: "2026-11-09",
      to: "2026-12-08",
      cogs: "0.0000",
      average_value: "100.0000",
      turns: null,
      days_on_hand: null,
    };
    mountScreen(<TurnaroundScreen />);
    await screen.findByText("Nothing to reorder.");
    fireEvent.press(screen.getByLabelText("Stock turns"));
    expect(await screen.findAllByText("Not enough activity")).toHaveLength(2);
    expect(screen.getByText("₹100.00")).toBeTruthy();
  });
});

describe("reorder rules on a stock item", () => {
  const rule = {
    item_id: "inv-1",
    warehouse_id: "w1",
    warehouse_name: "Main store",
    uom: "EA",
    reorder_point: "10.00000000",
    reorder_qty: "25",
    lead_time_days: 7,
    preferred_vendor_party_id: null,
    vendor_name: null,
    on_hand: "4",
    reserved: "0",
    on_order: "0",
    open_demand: "0",
    projected: "4",
    due: true,
    suggested_qty: "25",
    rule_version: 3,
  };
  const mount = () =>
    mountScreen(<ReorderRules itemId="inv-1" itemName="Widget" uom="EA" />);

  it("adds a rule at a warehouse that has none", async () => {
    reads["inventory/reorder_suggestions"] = { items: [], exceptions: [] };
    mount();
    fireEvent.press(await screen.findByText("Add a reorder rule"));
    fireEvent.press(screen.getByText("Save rule"));
    expect(screen.getByText("Enter a quantity above zero.")).toBeTruthy();
    expect(command).not.toHaveBeenCalled();
    fireEvent.changeText(screen.getByLabelText("Reorder point (EA)"), "5");
    fireEvent.changeText(screen.getByLabelText("Reorder quantity (EA)"), "20");
    fireEvent.press(screen.getByText("Save rule"));
    await waitFor(() => expect(command).toHaveBeenCalled());
    expect(command.mock.calls[0]![0]).toBe("inventory.replenishment.set");
    expect(command.mock.calls[0]![1]).toEqual({
      item_id: "inv-1",
      warehouse_id: "w1",
      expected_version: 0,
      reorder_point: "5",
      reorder_qty: "20",
      lead_time_days: 0,
      preferred_vendor_party_id: null,
    });
  });

  it("says where the item stands and removes a rule after asking", async () => {
    reads["inventory/reorder_suggestions"] = {
      items: [rule],
      exceptions: [],
    };
    const alert = jest.spyOn(Alert, "alert").mockImplementation(() => {});
    mount();
    expect(await screen.findByText("Reorder due. Order 25 EA.")).toBeTruthy();
    fireEvent.press(
      screen.getByLabelText("Change the reorder rule at Main store"),
    );
    fireEvent.press(screen.getByText("Remove rule"));
    expect(command).not.toHaveBeenCalled();
    act(() => alert.mock.calls[0]![2]![1]!.onPress!());
    await waitFor(() =>
      expect(command.mock.calls[0]![1]).toEqual({
        item_id: "inv-1",
        warehouse_id: "w1",
        expected_version: 3,
        clear: true,
      }),
    );
  });
});
