//! The two steps of a paid expense: what each asks, and that going back or being
//! refused loses nothing.

import React from "react";
import { fireEvent, screen, waitFor } from "@testing-library/react-native";

import { forgetDeviceDrafts, listDeviceDrafts } from "../src/lib/device-drafts";
import { QuickExpenseScreen } from "../src/screens/expenses/QuickExpenseScreen";
import { mountScreen, stopQueries } from "../test-support/mount";
import { StandIn, page, receipt } from "../test-support/stand-in";

const mockBack = jest.fn();
jest.mock("expo-router", () => ({
  useRouter: () => ({
    push: jest.fn(),
    replace: jest.fn(),
    back: mockBack,
    canGoBack: () => true,
  }),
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
}));
jest.mock("../src/lib/auth", () => ({ readAccessToken: () => "h.e30.s" }));
jest.mock("@react-native-async-storage/async-storage", () => {
  const store = new Map<string, string>();
  return {
    getItem: async (key: string) => store.get(key) ?? null,
    setItem: async (key: string, value: string) => void store.set(key, value),
    removeItem: async (key: string) => void store.delete(key),
  };
});
jest.mock("expo-file-system/legacy", () => ({
  documentDirectory: "file:///documents/",
}));

const server = new StandIn();
const bank = (id: string, name: string) => ({
  bank_account_id: id,
  display_name: name,
  currency: "INR",
  status: "ACTIVE",
  book_balance: "1.0000",
  funding_account_id: null,
  to_review_count: 0,
});
beforeEach(async () => {
  mockBack.mockClear();
  server.sent = [];
  server.answer = () => receipt("SUCCEEDED", { result: {} });
  server.reads = {
    "context/active_primary_book": "book-1",
    "banking/account_summaries": page([
      bank("bank-1", "Current"),
      bank("bank-2", "Savings"),
    ]),
    "core/accounts": page([
      {
        id: "a1",
        account_number: "5100",
        account_name: "Travel",
        account_type: "EXPENSE",
        is_active: true,
        balance: "0.0000",
      },
    ]),
    "commercial/list_contacts": page([]),
  };
  server.start();
  await forgetDeviceDrafts();
});
afterEach(() => {
  stopQueries();
  server.stop();
});

const next = () => screen.getByRole("button", { name: "Continue" });
const choose = async (field: string, option: string) => {
  fireEvent.press(await screen.findByLabelText(new RegExp(`^${field}`)));
  fireEvent.press(await screen.findByText(option));
};
const howMuch = async () => {
  mountScreen(<QuickExpenseScreen />);
  fireEvent.changeText(await screen.findByLabelText("Amount"), "250.5");
  await choose("Paid from", "Savings");
};

it("asks how much, then what for, and keeps both on the way back", async () => {
  await howMuch();
  expect(screen.getByText("How much was it?")).toBeTruthy();
  expect(screen.queryByLabelText("Memo")).toBeNull();
  fireEvent.press(next());
  // The question repeats the amount, so nothing has to be gone back to.
  await screen.findByText("What was ₹250.50 for?");
  fireEvent.changeText(screen.getByLabelText("Memo"), "Taxi");
  await choose("Category", "Travel");
  fireEvent.press(screen.getByLabelText("Back"));
  expect(screen.getByLabelText("Amount").props.value).toBe("250.5");
  expect(screen.getByLabelText("Paid from: Savings")).toBeTruthy();
  fireEvent.press(next());
  expect(screen.getByLabelText("Memo").props.value).toBe("Taxi");
  fireEvent.press(screen.getByText("Save expense"));
  await waitFor(() => expect(mockBack).toHaveBeenCalled());
  expect(server.sent[0]!.payload).toMatchObject({
    bank_account_id: "bank-2",
    amount: "250.5",
    account_id: "a1",
    memo: "Taxi",
  });
});

it("goes back to the day when its period is closed", async () => {
  server.answer = () => receipt("DENIED", { error_reason: "PERIOD_CLOSED" });
  await howMuch();
  fireEvent.press(next());
  await choose("Category", "Travel");
  fireEvent.press(screen.getByText("Save expense"));
  expect(await screen.findByText("That period is closed.")).toBeTruthy();
  expect(screen.getByText("How much was it?")).toBeTruthy();
  expect(screen.getByLabelText("Amount").props.value).toBe("250.5");
  // Read and put right, it is no longer said.
  fireEvent.press(screen.getByText("Done"));
  expect(await screen.findByText("Save expense")).toBeTruthy();
  expect(screen.queryByText("That period is closed.")).toBeNull();
});

it("can be written down without an amount while the server is out of reach", async () => {
  server.reads["banking/account_summaries"] = new Response("{}", {
    status: 503,
  });
  mountScreen(<QuickExpenseScreen />);
  await screen.findByText("Couldn’t load bank accounts.");
  await waitFor(() => expect(next()).toBeEnabled());
  fireEvent.press(next());
  fireEvent.changeText(screen.getByLabelText("Memo"), "Taxi");
  expect(screen.getByRole("button", { name: "Save expense" })).toBeDisabled();
  fireEvent.press(await screen.findByText("Keep on this phone"));
  await waitFor(() => expect(mockBack).toHaveBeenCalled());
  expect(await listDeviceDrafts("t1")).toMatchObject([
    { values: { kind: "expense", memo: "Taxi", amount: "" } },
  ]);
});
