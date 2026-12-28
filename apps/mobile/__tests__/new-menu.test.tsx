import React from "react";
import { fireEvent, screen, waitFor } from "@testing-library/react-native";
import AsyncStorage from "@react-native-async-storage/async-storage";

import { NewMenu } from "../src/components/new-menu";
import { getDeniedOperations } from "../src/lib/settings";
import { mountScreen, stopQueries } from "../test-support/mount";

const mockPush = jest.fn();
jest.mock("expo-router", () => ({
  useRouter: () => ({ push: mockPush }),
}));
jest.mock("@react-native-async-storage/async-storage", () => {
  const store = new Map<string, string>();
  return {
    getItem: jest.fn(async (key: string) => store.get(key) ?? null),
    setItem: jest.fn(async (key: string, value: string) => {
      store.set(key, value);
    }),
  };
});
jest.mock("../src/lib/ui-hooks", () => ({
  useActiveTenant: () => "fixture-tenant",
}));
jest.mock("@finops/api-client", () => ({
  ...jest.requireActual("@finops/api-client"),
  financeV2Api: {
    capabilities: jest.fn(async () => ({
      operations: [
        { operation: "commercial.document.draft", available: true },
        { operation: "journal.post", available: false },
      ],
    })),
  },
}));

afterEach(() => {
  stopQueries();
  jest.clearAllMocks();
});

/** The five rows, by name. */
const first = () =>
  screen.getAllByTestId(/^first-/).map((row) => row.props.accessibilityLabel);

describe("Add", () => {
  it("starts with one large action, the five most common, and the rest folded away", async () => {
    const view = mountScreen(<NewMenu />);
    expect(screen.getByText("Bills, receipts, bank statements")).toBeTruthy();
    expect(first()).toEqual([
      "Invoice",
      "Bill",
      "Expense",
      "Payment received",
      "Customer",
    ]);
    expect(screen.queryByText("Quote")).toBeNull();
    fireEvent.press(screen.getByRole("button", { name: "Scan or upload" }));
    expect(mockPush).toHaveBeenLastCalledWith("/money/documents/new");
    await waitFor(() => expect(view.client.isFetching()).toBe(0));
  });

  it("opens everything else in place, in groups, without what the role may not do", async () => {
    mountScreen(<NewMenu />);
    const more = screen.getByRole("button", { name: "Everything else" });
    expect(more.props.accessibilityState).toMatchObject({ expanded: false });
    fireEvent.press(more);
    for (const label of ["Customer", "Vendor", "Other"])
      expect(screen.getByRole("header", { name: label })).toBeTruthy();
    for (const name of [
      "Quote",
      "Sales order",
      "Credit note",
      "Purchase order",
      "Pay bills",
      "Vendor",
      "Item",
    ])
      expect(screen.getByRole("button", { name })).toBeTruthy();
    // Nothing is offered twice.
    expect(screen.getAllByRole("button", { name: "Invoice" })).toHaveLength(1);
    expect(screen.queryByText("Upload document")).toBeNull();
    await waitFor(() =>
      expect(screen.queryByText("Journal entry") === null).toBe(true),
    );
    expect((await getDeniedOperations()).has("journal.post")).toBe(true);
  });

  it("closes, opens the screen, and gives what the person uses one of the five places next time", async () => {
    const close = jest.fn();
    const before = mountScreen(<NewMenu onChoose={close} />);
    fireEvent.press(screen.getByRole("button", { name: "Everything else" }));
    fireEvent.press(screen.getByTestId("customer-new-quote"));
    expect(close).toHaveBeenCalled();
    expect(mockPush).toHaveBeenCalledWith("/sales/quotes/new");
    await waitFor(() => expect(AsyncStorage.setItem).toHaveBeenCalled());
    before.unmount();

    mountScreen(<NewMenu onChoose={close} />);
    expect(await screen.findByTestId("first-new-quote")).toBeTruthy();
    expect(first()).toEqual([
      "Invoice",
      "Bill",
      "Expense",
      "Payment received",
      "Quote",
    ]);
    // The one it replaced is still there, under Everything else.
    fireEvent.press(screen.getByRole("button", { name: "Everything else" }));
    expect(screen.getByTestId("customer-new-customer")).toBeTruthy();
  });
});
