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

describe("+ New", () => {
  it("shows the web's groups, without what the role may not do", async () => {
    mountScreen(<NewMenu />);
    for (const label of ["Customer", "Vendor", "Other"])
      expect(screen.getByRole("header", { name: label })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Quote" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Credit note" })).toBeTruthy();
    await waitFor(() =>
      expect(screen.queryByText("Journal entry") === null).toBe(true),
    );
    expect(screen.queryByText("Frequent")).toBeNull();
    expect((await getDeniedOperations()).has("journal.post")).toBe(true);
  });

  it("closes, opens the screen and repeats it under Frequent next time", async () => {
    const close = jest.fn();
    const first = mountScreen(<NewMenu onChoose={close} />);
    fireEvent.press(screen.getByTestId("customer-new-quote"));
    expect(close).toHaveBeenCalled();
    expect(mockPush).toHaveBeenCalledWith("/sales/quotes/new");
    await waitFor(() => expect(AsyncStorage.setItem).toHaveBeenCalled());
    first.unmount();

    mountScreen(<NewMenu onChoose={close} />);
    expect(await screen.findByText("Frequent")).toBeTruthy();
    expect(screen.getByTestId("frequent-new-quote")).toBeTruthy();
  });
});
