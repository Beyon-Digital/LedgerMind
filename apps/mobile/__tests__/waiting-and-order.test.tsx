//! Payments the bank was told to make, recorded from Needs you or from the
//! statement line that shows them; lists put in another order by the server;
//! and changes to a contact that are each their own.

import React from "react";
import { Alert } from "react-native";
import { fireEvent, screen, waitFor } from "@testing-library/react-native";

import { ReviewScreen } from "../src/screens/banking/ReviewScreen";
import { ContactsScreen } from "../src/screens/contacts/ContactsScreen";
import { ClaimsScreen } from "../src/screens/expenses/ClaimsScreen";
import { StatusDocumentList } from "../src/screens/money/StatusDocumentList";
import {
  WaitingPayments,
  useWaitingPayments,
} from "../src/screens/tasks/WaitingToRecord";
import { mountScreen, stopQueries } from "../test-support/mount";
import { StandIn, page, receipt } from "../test-support/stand-in";

const mockPush = jest.fn();
jest.mock("expo-router", () => ({
  useRouter: () => ({ push: mockPush, canGoBack: () => true }),
  useLocalSearchParams: () => ({}),
}));
jest.mock("../src/components/shell", () => ({
  ScreenShell: ({ children }: { children: React.ReactNode }) => children,
}));
jest.mock("../src/lib/ui-hooks", () => ({
  ...jest.requireActual("../src/lib/ui-hooks"),
  useActiveTenant: () => "t1",
}));
jest.mock("../src/lib/finance", () => ({
  ...jest.requireActual("../src/lib/finance"),
  usePrimaryBook: () => ({ data: "book-1", isLoading: false }),
}));

const line = (n: number, over = {}) => ({
  bank_line_id: `bl${n}`,
  booking_date: "2026-12-21",
  description: `NEFT ${n}`,
  reference: null,
  payee: null,
  by_reference: false,
  ...over,
});
const payment = (over = {}) => ({
  payment_run_line_id: "prl1",
  run_id: "r1",
  party_name: "Acme Supplies",
  amount: "96000.0000",
  currency: "INR",
  pay_date: "2026-12-20",
  book_id: "book-1",
  bank_account_name: "Current account",
  bank_lines: [line(1)],
  ...over,
});
const waitingFor = (...items: unknown[]) => {
  server.reads["payments/list_waiting"] = page(items);
};
function Waiting() {
  return <WaitingPayments state={useWaitingPayments()} />;
}

const server = new StandIn();
const asked: string[] = [];
beforeEach(() => {
  jest.clearAllMocks();
  asked.length = 0;
  server.sent = [];
  server.reads = {};
  server.answer = () => receipt("SUCCEEDED", { result: {} });
  server.start(asked);
});
afterEach(() => {
  stopQueries();
  server.stop();
  jest.restoreAllMocks();
});

describe("a payment waiting to be recorded", () => {
  it("is recorded against the statement line that shows it, after a look", async () => {
    waitingFor(payment());
    mountScreen(<Waiting />);
    fireEvent.press(
      await screen.findByLabelText("Record: payment to Acme Supplies"),
    );
    expect(server.sent).toHaveLength(0);
    expect(screen.getByText("₹96,000.00 from Current account")).toBeTruthy();
    fireEvent.press(screen.getAllByText("Record").at(-1)!);
    await waitFor(() => expect(server.sent).toHaveLength(1));
    expect(server.sent[0]).toMatchObject({
      operation: "banking.line.categorize",
      payload: {
        bank_line_id: "bl1",
        book_id: "book-1",
        payment_run_line_id: "prl1",
      },
    });
  });

  it("picks no line for the person when more than one could be it", async () => {
    waitingFor(payment({ bank_lines: [line(1), line(2)] }));
    mountScreen(<Waiting />);
    fireEvent.press(await screen.findByText("Record"));
    fireEvent.press(screen.getAllByText("Record").at(-1)!);
    expect(server.sent).toHaveLength(0);
    fireEvent.press(screen.getByText("NEFT 2"));
    fireEvent.press(screen.getAllByText("Record").at(-1)!);
    await waitFor(() => expect(server.sent).toHaveLength(1));
    expect(server.sent[0]!.payload.bank_line_id).toBe("bl2");
  });

  it("starts from the one line that names it", async () => {
    waitingFor(
      payment({ bank_lines: [line(1), line(2, { by_reference: true })] }),
    );
    mountScreen(<Waiting />);
    fireEvent.press(await screen.findByText("Record"));
    fireEvent.press(screen.getAllByText("Record").at(-1)!);
    await waitFor(() => expect(server.sent).toHaveLength(1));
    expect(server.sent[0]!.payload.bank_line_id).toBe("bl2");
  });

  it("asks for a statement when no line shows it, and says a refusal in words", async () => {
    waitingFor(payment({ bank_lines: [] }));
    const none = mountScreen(<Waiting />);
    fireEvent.press(await screen.findByText("Import a statement"));
    expect(mockPush).toHaveBeenCalledWith("/banking/import");
    none.unmount();
    stopQueries();

    waitingFor(payment());
    server.answer = () =>
      receipt("DENIED", { error_reason: "payment_not_in_file" });
    mountScreen(<Waiting />);
    fireEvent.press(await screen.findByText("Record"));
    fireEvent.press(screen.getAllByText("Record").at(-1)!);
    expect(await screen.findByText(/already paid, returned/)).toBeTruthy();
  });
});

describe("a statement line that is one of those payments", () => {
  it("records the payment, and is not offered a rule or a plain category", async () => {
    server.reads["banking/review_queue"] = page([
      {
        bank_line_id: "bl1",
        bank_account_id: "b1",
        bank_account_name: "Current account",
        booking_date: "2026-12-21",
        value_date: null,
        amount: "96000.0000",
        direction: "OUT",
        currency: "INR",
        description: "NEFT 1",
        reference: null,
        payee: null,
        row_version: 1,
        open_session_id: null,
        suggestion: null,
        recorded_entry: null,
        rule_suggestion: {
          rule_id: "r1",
          name: "Transfers",
          row_version: 1,
          account_id: "a1",
        },
        payment_suggestions: [
          {
            payment_run_line_id: "prl1",
            run_id: "r1",
            party_name: "Acme Supplies",
            pay_date: "2026-12-20",
            payment_reference: "P-1",
            by_reference: true,
          },
        ],
      },
    ]);
    server.reads["banking/account_summaries"] = page([]);
    mountScreen(<ReviewScreen />);
    expect(
      await screen.findByText(/^Your payment to Acme Supplies/),
    ).toBeTruthy();
    expect(screen.queryByText("Accept") === null).toBe(true);
    expect(screen.queryByText("Categorize") === null).toBe(true);
    fireEvent.press(screen.getByText("Record payment"));
    await waitFor(() => expect(server.sent).toHaveLength(1));
    expect(server.sent[0]!.payload).toMatchObject({
      bank_line_id: "bl1",
      payment_run_line_id: "prl1",
    });
  });
});

describe("a list in another order", () => {
  const reads = (name: string) => asked.filter((url) => url.includes(name));

  it("asks the server for it, from the first page", async () => {
    server.reads["commercial/list_with_status"] = {
      items: [],
      next_cursor: null,
    };
    server.reads["commercial/status_totals"] = page([]);
    server.reads["commercial/list_contacts"] = page([]);
    mountScreen(<StatusDocumentList kind="INVOICE" />);
    fireEvent.press(await screen.findByLabelText("Order: Newest first"));
    await waitFor(() => expect(reads("list_with_status")).toHaveLength(1));
    expect(reads("list_with_status")[0]).not.toContain("sort=");
    fireEvent.press(screen.getByText("Highest amount"));
    await waitFor(() => expect(reads("list_with_status")).toHaveLength(2));
    const next = reads("list_with_status")[1]!;
    expect(next).toContain("sort=total&direction=desc");
    expect(next).not.toContain("cursor=");
    expect(screen.getByLabelText("Order: Highest amount")).toBeTruthy();
  });

  it("works for claims too", async () => {
    server.reads["expenses/list_claims"] = page([]);
    mountScreen(<ClaimsScreen />);
    fireEvent.press(await screen.findByLabelText("Order: Newest first"));
    fireEvent.press(screen.getByText("Claimant, A to Z"));
    await waitFor(() =>
      expect(reads("list_claims").at(-1)).toContain(
        "sort=claimant&direction=asc",
      ),
    );
  });
});

describe("a change to a contact", () => {
  const contact = {
    id: "c1",
    party_id: "p1",
    row_version: 3,
    name: "Acme Supplies",
    kind: "VENDOR",
    is_active: true,
    email: "",
    phone: "",
    notes: "",
  };
  beforeEach(() => {
    server.reads["commercial/list_contacts"] = page([contact]);
  });
  const turnOff = async () => {
    fireEvent.press(await screen.findByText("Deactivate"));
    const buttons = (Alert.alert as jest.Mock).mock.calls.at(-1)![2];
    buttons.at(-1).onPress();
  };

  it("is not taken for done when it was refused, and is tried again as a new one", async () => {
    jest.spyOn(Alert, "alert").mockImplementation(() => undefined);
    server.answer = () => receipt("DENIED", { error_reason: "party_in_use" });
    mountScreen(
      <ContactsScreen kind="VENDOR" title="Vendors" plural="Vendors" />,
    );
    await turnOff();
    expect(
      await screen.findByText(/^Acme Supplies is still active\./),
    ).toBeTruthy();
    await turnOff();
    await waitFor(() => expect(server.sent).toHaveLength(2));
    // The first answer was a no: repeating its key would only repeat the no.
    expect(server.sent[1]!.key).not.toBe(server.sent[0]!.key);
    expect(server.sent[1]!.payload).toEqual(server.sent[0]!.payload);
  });
});
