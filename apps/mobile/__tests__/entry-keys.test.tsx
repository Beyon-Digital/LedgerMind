//! Two equal entries are two entries, and one entry is recorded once however
//! often its answer is lost. The stand-in keeps books as the server does: a key
//! it knows gets the same answer again, and other content under it is refused.

import React from "react";
import { act, fireEvent, screen, waitFor } from "@testing-library/react-native";
import { ApiError } from "@finops/api-client";

import {
  CHANGED_AFTER_RECORDING,
  Refused,
  decide,
} from "../src/lib/attempt-key";
import { forgetDeviceDrafts } from "../src/lib/device-drafts";
import { runV2Command } from "../src/lib/payments";
import { AccountsScreen } from "../src/screens/accounts/AccountsScreen";
import { ContactsScreen } from "../src/screens/contacts/ContactsScreen";
import { QuickExpenseScreen } from "../src/screens/expenses/QuickExpenseScreen";
import { InvoiceNewScreen } from "../src/screens/money/InvoiceNewScreen";
import { ReceiptScreen } from "../src/screens/money/ReceiptScreen";
import { mountScreen, stopQueries } from "../test-support/mount";
import { StandIn, page, receipt, type Sent } from "../test-support/stand-in";

const mockReplace = jest.fn();
const mockBack = jest.fn();
let mockParams: Record<string, string> = {};
jest.mock("expo-router", () => ({
  useRouter: () => ({
    push: jest.fn(),
    replace: mockReplace,
    back: mockBack,
    canGoBack: () => true,
  }),
  useLocalSearchParams: () => mockParams,
}));
jest.mock("../src/components/shell", () => {
  const { Pressable } = jest.requireActual("react-native");
  return {
    ScreenShell: ({
      headerAction,
      children,
    }: {
      headerAction?: { label: string; onPress: () => void };
      children: React.ReactNode;
    }) => (
      <>
        {headerAction ? (
          <Pressable
            accessibilityLabel={headerAction.label}
            onPress={headerAction.onPress}
          />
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
/** What the server has recorded, by key. */
let books: Map<string, { payload: string; command: Sent }>;
/** Answers to lose, after recording what they answered. */
let lose = 0;
const count = (operation: string) =>
  [...books.values()].filter((e) => e.command.operation === operation).length;

const RESULTS: Record<string, unknown> = {
  "commercial.document.draft": { header_id: "h1", temporary_ref: "D-1" },
  "payments.receipt.record": { settlement_id: "s1" },
};

beforeEach(async () => {
  books = new Map();
  lose = 0;
  mockParams = {};
  mockReplace.mockClear();
  mockBack.mockClear();
  server.sent = [];
  server.answer = (command) => {
    const payload = JSON.stringify(command.payload);
    const known = books.get(command.key);
    if (known && known.payload !== payload)
      throw new Error("Other content under a known key.");
    books.set(command.key, { payload, command });
    if (lose > 0) {
      lose -= 1;
      return new TypeError("Network request failed");
    }
    return receipt("SUCCEEDED", {
      result: RESULTS[command.operation] ?? { party_id: "p1" },
    });
  };
  server.reads = {
    "context/active_primary_book": "book-1",
    "banking/account_summaries": page([
      {
        bank_account_id: "bank-1",
        display_name: "Current",
        currency: "INR",
        status: "ACTIVE",
        book_balance: "1.0000",
        funding_account_id: null,
        to_review_count: 0,
      },
    ]),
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
    "commercial/list_contacts": page([
      { party_id: "p1", name: "Northstar", kind: "CUSTOMER", id: "p1" },
    ]),
    "receivables/list_open_items": page([
      {
        open_item_id: "oi1",
        origin_header_id: "h1",
        party_id: "p1",
        book_id: "book-1",
        document_number: "INV-1",
        currency: "INR",
        original_amount: "100.0000",
        posted_date: "2026-12-01",
        due_date: "2026-12-10",
        lifecycle: "OPEN",
        allocated_total: "0.0000",
        open_amount: "100.0000",
        row_version: 1,
      },
    ]),
  };
  server.start();
  await forgetDeviceDrafts();
});
afterEach(() => {
  stopQueries();
  server.stop();
});

/** Answers the step shown and waits for the next question. */
async function onTo(question: string): Promise<void> {
  fireEvent.press(await screen.findByText("Continue"));
  await screen.findByText(question);
}

async function fillInvoice(memo: string): Promise<void> {
  fireEvent.press(await screen.findByText("Choose a customer"));
  fireEvent.press(await screen.findByText("Northstar"));
  await onTo("What are the terms?");
  fireEvent.press(screen.getByText("Choose a currency"));
  fireEvent.press(await screen.findByText("INR · Indian rupee"));
  await onTo("What are you charging for?");
  fireEvent.press(screen.getByText("Add line"));
  fireEvent.changeText(
    await screen.findByPlaceholderText("Design sprint, March"),
    "Consulting",
  );
  fireEvent.changeText(screen.getByLabelText("Unit price (INR)"), "100.0000");
  fireEvent.press(screen.getByText("Done"));
  await onTo("Anything to add?");
  fireEvent.changeText(
    screen.getByPlaceholderText("March services, PO 4471…"),
    memo,
  );
  await onTo("All correct?");
}

/** One entry of each kind: `fill` types it, `save` sends it. */
const forms: {
  name: string;
  operation: string;
  screen: () => React.ReactElement;
  fill: () => Promise<void>;
  save: string;
}[] = [
  {
    name: "journal",
    operation: "journal.post",
    screen: () => <AccountsScreen />,
    fill: async () => {
      await waitFor(() => {
        fireEvent.press(screen.getByText("Journal entry"));
        expect(screen.getByPlaceholderText("Client deposit")).toBeTruthy();
      });
      fireEvent.changeText(
        screen.getByPlaceholderText("Client deposit"),
        "Petty cash",
      );
      fireEvent.press(screen.getByText("Continue"));
      for (const account of ["Travel", "Cash"]) {
        fireEvent.press(await screen.findByText("Add line"));
        fireEvent.press(await screen.findByLabelText(/^Account: Choose/));
        fireEvent.press((await screen.findAllByText(account)).at(-1)!);
        // The second line comes with the side and the amount that balance.
        if (account === "Travel")
          fireEvent.changeText(screen.getByPlaceholderText("0.00"), "50.0000");
        fireEvent.press(screen.getByText("Add"));
      }
      fireEvent.press(screen.getByText("Continue"));
      await screen.findByText("All correct?");
    },
    save: "Post entry",
  },
  {
    name: "customer",
    operation: "commercial.party.create",
    screen: () => (
      <ContactsScreen kind="CUSTOMER" title="Customers" plural="Customers" />
    ),
    fill: async () => {
      fireEvent.press(await screen.findByLabelText("New customer"));
      fireEvent.changeText(
        await screen.findByPlaceholderText("Ada Supplies"),
        "Asha Rao",
      );
    },
    save: "Create customer",
  },
  {
    name: "expense",
    operation: "purchases.expense.record",
    screen: () => <QuickExpenseScreen />,
    fill: async () => {
      fireEvent.changeText(screen.getByLabelText("Amount"), "250");
      await waitFor(() =>
        expect(screen.getByLabelText(/^Paid from/)).toHaveTextContent(
          /Current/,
        ),
      );
      await onTo("What was ₹250.00 for?");
      fireEvent.press(screen.getByLabelText(/^Category/));
      fireEvent.press(await screen.findByText("Travel"));
    },
    save: "Save expense",
  },
  {
    name: "customer payment",
    operation: "payments.receipt.record",
    screen: () => <ReceiptScreen />,
    fill: async () => {
      fireEvent.press(await screen.findByText(/^INV-1/));
      await onTo("What did you receive?");
      fireEvent.changeText(screen.getByLabelText("Amount (INR)"), "40.0000");
      fireEvent.changeText(screen.getByPlaceholderText("REC-040"), "Cash");
      fireEvent.press(screen.getByText("Choose an account"));
      fireEvent.press(await screen.findByText(/Cash$/));
      await onTo("All correct?");
    },
    save: "Receive payment",
  },
  {
    name: "invoice",
    operation: "commercial.document.draft",
    screen: () => <InvoiceNewScreen />,
    fill: () => fillInvoice(""),
    save: "Save draft",
  },
];

describe.each(forms)("the same $name", ({ operation, screen: form, ...f }) => {
  const enter = async (sends: number) => {
    const view = mountScreen(form());
    await f.fill();
    fireEvent.press(screen.getByText(f.save));
    await waitFor(() =>
      expect(server.sent.length).toBeGreaterThanOrEqual(sends),
    );
    await act(async () => undefined);
    return view;
  };

  it("entered twice is recorded twice", async () => {
    (await enter(1)).unmount();
    (await enter(2)).unmount();
    expect(server.sent[1]!.payload).toEqual(server.sent[0]!.payload);
    expect(count(operation)).toBe(2);
  });

  it("is recorded once when its answer was lost and it is saved again", async () => {
    lose = 2; // the first try and the client's own retry of it
    const view = await enter(2);
    expect(count(operation)).toBe(1);
    fireEvent.press(screen.getByText(f.save));
    await waitFor(() => expect(server.sent).toHaveLength(3));
    expect(count(operation)).toBe(1);
    view.unmount();
  });
});

describe("a kept invoice", () => {
  it("is recorded once when its first try got through, and an equal one after it again", async () => {
    const invoice = forms.at(-1)!;
    lose = 2;
    const first = mountScreen(<InvoiceNewScreen />);
    await fillInvoice("Retainer");
    fireEvent.press(screen.getByText(invoice.save));
    fireEvent.press(await screen.findByText("Keep on this phone"));
    await waitFor(() => expect(mockReplace).toHaveBeenCalled());
    first.unmount();

    const again = mountScreen(<InvoiceNewScreen />);
    fireEvent.press(await screen.findByText("Retainer"));
    // It opens on all of it, ready to send.
    fireEvent.press(await screen.findByText(invoice.save));
    await waitFor(() => expect(server.sent).toHaveLength(3));
    await act(async () => undefined);
    expect(count("commercial.document.draft")).toBe(1);
    again.unmount();

    const next = mountScreen(<InvoiceNewScreen />);
    await fillInvoice("Retainer");
    fireEvent.press(screen.getByText(invoice.save));
    await waitFor(() => expect(count("commercial.document.draft")).toBe(2));
    next.unmount();
  });
});

describe("a decision on one record", () => {
  it("goes again with its key only while it has no answer", async () => {
    const keys: string[] = [];
    const send = (reply: Error | string) => (key: string) => {
      keys.push(key);
      return reply instanceof Error
        ? Promise.reject(reply)
        : Promise.resolve(reply);
    };
    await decide("issue", "h1", send(new TypeError("lost"))).catch(() => null);
    await decide("issue", "h1", send(new Refused("period closed"))).catch(
      () => null,
    );
    // Refused for a reason that has since gone: it must be judged afresh.
    await decide("issue", "h1", send("done"));
    await decide("issue", "h2", send("done"));
    expect(keys[1]).toBe(keys[0]);
    expect(new Set(keys).size).toBe(3);
  });

  it("is not done when the server recorded a refusal, and reads its result", async () => {
    server.answer = () => receipt("DENIED", { error_reason: "limit_exceeded" });
    await expect(runV2Command("payments.release", {})).rejects.toThrow(
      "limit_exceeded",
    );
    server.answer = () =>
      receipt("SUCCEEDED", { result: { intent_id: "pi-1" } });
    await expect(
      runV2Command("payments.prepare", {}, { entry: "k1" }),
    ).resolves.toMatchObject({ result: { intent_id: "pi-1" } });
    expect(server.sent.at(-1)!.key).toBe("k1");
  });

  it("says so when a lost try was recorded and the form has changed since", () => {
    const { queryError } = jest.requireActual("../src/lib/ui-hooks");
    expect(
      queryError(new ApiError(409, "conflict", "payload_digest_mismatch")),
    ).toBe(CHANGED_AFTER_RECORDING);
  });
});
