//! The wizards that make an item, a journal entry and a purchase request: the
//! order of their questions, and that going back keeps what was typed.

import React from "react";
import { act, fireEvent, screen, waitFor } from "@testing-library/react-native";

import { AccountsScreen } from "../src/screens/accounts/AccountsScreen";
import { ItemEditorScreen } from "../src/screens/items/ItemEditorScreen";
import { ProcurementScreen } from "../src/screens/procurement/ProcurementScreen";
import { mountScreen, stopQueries } from "../test-support/mount";
import { StandIn, page, receipt } from "../test-support/stand-in";

let mockParams: Record<string, string> = {};
jest.mock("expo-router", () => {
  const { View } = jest.requireActual("react-native");
  return {
    useRouter: () => ({
      push: jest.fn(),
      back: jest.fn(),
      replace: jest.fn(),
      canGoBack: () => true,
    }),
    useLocalSearchParams: () => mockParams,
    Stack: {
      Screen: ({
        options,
      }: {
        options: {
          headerLeft?: () => React.ReactNode;
          headerRight?: () => React.ReactNode;
        };
      }) => (
        <View>
          {options.headerLeft?.()}
          {options.headerRight?.()}
        </View>
      ),
    },
  };
});
jest.mock("../src/lib/ui-hooks", () => ({
  ...jest.requireActual("../src/lib/ui-hooks"),
  useActiveTenant: () => "t1",
}));
jest.mock("../src/lib/auth", () => ({ readAccessToken: () => "h.e30.s" }));
jest.mock("../src/screens/purchases/OrdersList", () => ({
  OrdersList: () => null,
}));

const server = new StandIn();

beforeEach(() => {
  mockParams = {};
  server.sent = [];
  server.answer = () => receipt("SUCCEEDED", { result: {} });
  server.reads = {
    "context/active_primary_book": "book-1",
    "/api/v1/preferences": { base_currency: "INR", country: "IN" },
    "core/accounts": page(
      [
        ["a1", "5100", "Travel", "EXPENSE"],
        ["a2", "1000", "Cash", "ASSET"],
      ].map(([id, account_number, account_name, account_type]) => ({
        id,
        account_number,
        account_name,
        account_type,
        is_active: true,
        balance: "0.0000",
      })),
    ),
    "procurement/list_requisitions": page([]),
  };
  server.start();
});
afterEach(() => {
  stopQueries();
  server.stop();
});

const at = (words: string) =>
  waitFor(() =>
    expect(
      screen
        .getAllByRole("progressbar")
        .map((bar) => bar.props.accessibilityValue?.text),
    ).toContain(words),
  );
const go = async (button: string, question: string) => {
  fireEvent.press(await screen.findByText(button));
  await screen.findByText(question);
};
const back = async (question: string) => {
  fireEvent.press(screen.getByLabelText("Back"));
  await screen.findByText(question);
};

it("asks for an item: what, price, tax, stock, then all of it", async () => {
  mockParams = { id: "new" };
  mountScreen(<ItemEditorScreen />);
  await screen.findByText("What are you adding?");
  await at("Step 1 of 5");
  fireEvent.changeText(screen.getByLabelText("Name"), "Widget");
  fireEvent.changeText(screen.getByLabelText("Code"), "WID-1");
  await go("Continue", "What does it sell for?");
  fireEvent.changeText(screen.getByLabelText("Default price (INR)"), "12.5");
  await go("Continue", "How is it taxed?");
  fireEvent.press(screen.getByLabelText("Tax category: Not set"));
  fireEvent.press(await screen.findByText("GST 18%"));

  await back("What does it sell for?");
  expect(screen.getByLabelText("Default price (INR)").props.value).toBe("12.5");
  await back("What are you adding?");
  expect(screen.getByLabelText("Name").props.value).toBe("Widget");

  await go("Continue", "What does it sell for?");
  await go("Continue", "How is it taxed?");
  await go("Continue", "Do you keep stock of it?");
  await go("Skip", "All correct?");
  await at("Step 5 of 5");
  expect(screen.getByText("GST 18%")).toBeTruthy();

  // A service has no stock to keep.
  fireEvent.press(screen.getByLabelText(/^Item\./));
  fireEvent.press(await screen.findByText("Service"));
  await at("Step 1 of 4");
  // One answer changed: straight back to all of it.
  await go("Done", "All correct?");
  fireEvent.press(screen.getByText("Create item"));
  await waitFor(() => expect(server.sent).toHaveLength(1));
  expect(server.sent[0]!.payload).toMatchObject({
    sku: "WID-1",
    item_kind: "SERVICE",
    tax_category: "gst-18",
    price: { unit_price: "12.5", currency: "INR" },
  });
  await act(async () => undefined);
});

it("asks for a journal entry: what, its lines, then all of it", async () => {
  mockParams = { new: "journal" };
  mountScreen(<AccountsScreen />);
  await screen.findByText("What is this entry for?");
  fireEvent.changeText(
    screen.getByPlaceholderText("Client deposit"),
    "Petty cash",
  );
  await go("Continue", "Which accounts change?");
  await at("Step 2 of 3");
  const line = async (account: string, amount?: string) => {
    fireEvent.press(screen.getByText("Add line"));
    fireEvent.press(await screen.findByLabelText("Account: Choose an account"));
    fireEvent.press((await screen.findAllByText(account)).at(-1)!);
    if (amount)
      fireEvent.changeText(screen.getByPlaceholderText("0.00"), amount);
    fireEvent.press(screen.getByText("Add"));
  };
  await line("Travel", "50.10");
  await go("Continue", "All correct?");
  // Said, not stopped: the server decides.
  expect(screen.getByText("Debits and credits are 50.10 apart.")).toBeTruthy();
  await back("Which accounts change?");
  await line("Cash");
  await back("What is this entry for?");
  expect(screen.getByPlaceholderText("Client deposit").props.value).toBe(
    "Petty cash",
  );

  // Put away and opened again, it is the same entry.
  fireEvent.press(screen.getByLabelText("Back"));
  fireEvent.press(await screen.findByText("Journal entry"));
  expect(await screen.findByDisplayValue("Petty cash")).toBeTruthy();
  await go("Continue", "Which accounts change?");
  expect(screen.getByText("5100 · Debit")).toBeTruthy();
  expect(screen.getByText("1000 · Credit")).toBeTruthy();
  await go("Continue", "All correct?");
  expect(screen.queryByText(/apart\.$/)).toBeNull();
  fireEvent.press(screen.getByText("Post entry"));
  await screen.findByText("Chart of accounts");
  expect(server.sent[0]!.payload).toMatchObject({
    book_id: "book-1",
    description: "Petty cash",
    lines: [
      { account_number: "5100", debit: "50.10", credit: "0.0000" },
      { account_number: "1000", debit: "0.0000", credit: "50.1" },
    ],
  });
});

it("goes back to the lines when the entry does not balance", async () => {
  server.answer = () =>
    receipt("FAILED", { error_reason: "posting_unbalanced:5:0" });
  mockParams = { new: "journal" };
  mountScreen(<AccountsScreen />);
  await go("Continue", "Which accounts change?");
  fireEvent.press(screen.getByText("Add line"));
  fireEvent.press(await screen.findByLabelText("Account: Choose an account"));
  fireEvent.press((await screen.findAllByText("Travel")).at(-1)!);
  fireEvent.changeText(screen.getByPlaceholderText("0.00"), "5");
  fireEvent.press(screen.getByText("Add"));
  await go("Continue", "All correct?");
  fireEvent.press(screen.getByText("Post entry"));
  expect(
    await screen.findByText("Debits and credits must be equal."),
  ).toBeTruthy();
  expect(screen.getByText("Which accounts change?")).toBeTruthy();
  expect(screen.getByText("5100 · Debit")).toBeTruthy();
});

it("asks for a purchase: what, when and why, then all of it", async () => {
  mountScreen(<ProcurementScreen />);
  await waitFor(() => {
    if (screen.queryByText("What do you need?")) return;
    fireEvent.press(screen.getByLabelText("Request a purchase"));
    throw new Error("not open yet");
  });
  await at("Step 1 of 3");
  const continues = () =>
    screen.getByRole("button", { name: "Continue" }).props.accessibilityState;
  expect(continues().disabled).toBe(true);
  fireEvent.changeText(
    screen.getByPlaceholderText("e.g. 20 packing cartons"),
    "Cartons",
  );
  fireEvent.changeText(screen.getByPlaceholderText("Optional"), "7.25");
  await go("Continue", "When and why?");
  fireEvent.changeText(
    screen.getByPlaceholderText("Why this purchase"),
    "Out of stock",
  );
  await back("What do you need?");
  expect(
    screen.getByPlaceholderText("e.g. 20 packing cartons").props.value,
  ).toBe("Cartons");
  await go("Continue", "When and why?");
  await go("Continue", "All correct?");
  fireEvent.press(screen.getByText("Request"));
  await screen.findByText("Request submitted.");
  expect(server.sent[0]!.payload).toEqual({
    book_id: "book-1",
    currency: "INR",
    needed_by: null,
    justification: "Out of stock",
    lines: [
      {
        line_kind: "GOODS",
        description: "Cartons",
        quantity: "1",
        estimated_unit_price: "7.25",
      },
    ],
  });
});
