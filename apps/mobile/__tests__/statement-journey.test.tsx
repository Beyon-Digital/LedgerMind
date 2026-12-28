//! A bank statement from the file to sorted payments: what was read is shown,
//! goes to the account its digits name, and every payment is then linked to an
//! invoice or bill or filed with the others of the same person or shop.

import React from "react";
import { act, fireEvent, screen, waitFor } from "@testing-library/react-native";

import { uploadDocument } from "../src/lib/documents";
import { registerEvidence } from "../src/lib/money-out";
import { handStatement } from "../src/lib/statement-file";
import {
  AddStatementScreen,
  accountFor,
} from "../src/screens/banking/AddStatementScreen";
import { ReviewScreen } from "../src/screens/banking/ReviewScreen";
import { mountScreen, stopQueries } from "../test-support/mount";
import { StandIn, page, receipt } from "../test-support/stand-in";

const mockReplace = jest.fn();
jest.mock("expo-router", () => ({
  useRouter: () => ({
    push: jest.fn(),
    replace: mockReplace,
    back: jest.fn(),
    canGoBack: () => true,
  }),
  useLocalSearchParams: () => ({}),
  useNavigation: () => ({ addListener: () => () => undefined }),
}));
jest.mock("../src/components/shell", () => ({
  ScreenShell: ({
    children,
    footer,
  }: {
    children: React.ReactNode;
    footer?: React.ReactNode;
  }) => (
    <>
      {children}
      {footer}
    </>
  ),
}));
jest.mock("../src/lib/documents", () => ({
  ...jest.requireActual("../src/lib/documents"),
  uploadDocument: jest.fn(),
}));
jest.mock("../src/lib/money-out", () => ({
  ...jest.requireActual("../src/lib/money-out"),
  registerEvidence: jest.fn(async () => ({ receipt: null })),
}));
jest.mock("../src/lib/ui-hooks", () => ({
  ...jest.requireActual("../src/lib/ui-hooks"),
  useActiveTenant: () => "t1",
  shortDate: (iso: string) => iso,
}));
jest.mock("../src/lib/finance", () => ({
  ...jest.requireActual("../src/lib/finance"),
  usePrimaryBook: () => ({ data: "book-1" }),
}));
jest.mock("../src/lib/items", () => ({
  ...jest.requireActual("../src/lib/items"),
  useCan: () => () => true,
}));
const mockChart = [
  ["a-own", "Owner equity", "EQUITY"],
  ["a-travel", "Travel", "EXPENSE"],
  ["a-ops", "Operating expenses", "EXPENSE"],
  ["a-sales", "Sales revenue", "REVENUE"],
].map(([id, account_name, account_type]) => ({
  id,
  account_name,
  account_type,
  account_number: "1",
  is_active: true,
}));
jest.mock("../src/lib/pickers", () => ({
  ...jest.requireActual("../src/lib/pickers"),
  useChart: () => ({ data: mockChart, isLoading: false }),
}));

const TEXT = `EXAMPLE BANK
Account No. XXXXXX4321   Currency INR
Date Description Debit Credit Balance
01-04-2026 OPENING BALANCE 1,000.00
02-04-2026 UPI/Corner Cafe/123/tea 100.00 900.00
03-04-2026 UPI/Corner Cafe/124/tea 50.00 850.00
04-04-2026 NEFT/ORBIT LLP/609 500.00 1,350.00
`;
const server = new StandIn();
beforeEach(() => {
  jest.clearAllMocks();
  server.sent = [];
  server.reads = { "banking/account_summaries": page([summary]) };
  server.answer = () => receipt("SUCCEEDED", { result: {} });
  server.start();
});
afterEach(() => {
  stopQueries();
  server.stop();
});

const summary = {
  bank_account_id: "bank-1",
  display_name: "Example savings",
  currency: "INR",
  status: "ACTIVE",
  book_balance: "1.0000",
  funding_account_id: "a-bank",
  to_review_count: 3,
};

describe("adding a statement", () => {
  const pdf = {
    uri: "file:///s.pdf",
    name: "april.pdf",
    mimeType: "application/pdf",
    size: 10,
  };
  beforeEach(() => {
    jest.mocked(uploadDocument).mockResolvedValue({
      id: "m1",
      original_filename: "april.pdf",
    } as never);
    server.reads["media/m1/extract"] = { extraction: { text: TEXT } };
    server.reads["banking/list_accounts"] = page([
      {
        ...summary,
        external_ref_masked: "****4321",
        ledger_account_id: "a-bank",
      },
      {
        ...summary,
        bank_account_id: "bank-2",
        display_name: "Other",
        external_ref_masked: "****9999",
      },
    ]);
  });

  it("shows what a PDF holds, picks its account, and adds the payments", async () => {
    server.answer = ({ operation }) =>
      receipt("SUCCEEDED", {
        result:
          operation === "banking.import.stage"
            ? { import_id: "imp" }
            : operation === "banking.import.parse"
              ? { parsed: 3, malformed: 0 }
              : { committed: 3, deduplicated: 0, malformed: 0 },
      });
    handStatement(pdf);
    mountScreen(<AddStatementScreen />);
    expect(await screen.findByText("3 payments found")).toBeTruthy();
    expect(screen.getByText("Every balance adds up")).toBeTruthy();
    expect(screen.getByText("₹150.00")).toBeTruthy();
    await screen.findByText("Example savings");
    expect(server.sent).toHaveLength(0);
    fireEvent.press(screen.getByText("Add 3 payments"));
    await waitFor(() =>
      expect(mockReplace).toHaveBeenCalledWith(
        "/banking/review?bank_account_id=bank-1",
      ),
    );
    expect(server.sent.map((c) => c.operation)).toEqual([
      "banking.import.stage",
      "banking.import.parse",
      "banking.import.commit",
    ]);
    const { content, mapping, bank_account_id } = server.sent[0]!.payload as {
      content: number[];
      mapping: { columns: Record<string, string> };
      bank_account_id: string;
    };
    expect(bank_account_id).toBe("bank-1");
    // Each line is named for good, so an overlapping statement adds it once.
    expect(mapping.columns.provider_ref).toBe("Line");
    expect(new TextDecoder().decode(Uint8Array.from(content))).toContain(
      "2026-04-02",
    );
    // The original is kept as a statement.
    expect(jest.mocked(registerEvidence).mock.calls[0]![0]).toMatchObject({
      document_type: "BANK_STATEMENT",
      source_media_object_id: "m1",
    });
  });

  it("says a locked PDF is locked, and that another paper is no statement", async () => {
    server.reads["media/m1/extract"] = () =>
      new Response(
        JSON.stringify({
          error: { code: "DOCUMENT_ENCRYPTED", message: "encrypted" },
        }),
        { status: 422 },
      );
    handStatement(pdf);
    const first = mountScreen(<AddStatementScreen />);
    expect(await screen.findByText(/locked with a password/)).toBeTruthy();
    first.unmount();
    stopQueries();

    server.reads["media/m1/extract"] = {
      extraction: { text: "INVOICE 12\nTotal 500.00" },
    };
    handStatement(pdf);
    mountScreen(<AddStatementScreen />);
    expect(await screen.findByText("No payments found")).toBeTruthy();
    expect(server.sent).toHaveLength(0);
  });

  it("goes by the statement's digits, and never to another account", () => {
    const known = (id: string, last4: string) => ({
      bank_account_id: id,
      display_name: id,
      currency: "INR",
      last4,
    });
    const digits = { accountLast4: "4321" };
    expect(
      accountFor(digits, [known("a", "1"), known("b", "4321")], true),
    ).toBe("b");
    expect(accountFor(digits, [known("a", "9999")], true)).toBe("new");
    expect(accountFor({ accountLast4: "" }, [known("a", "9999")], true)).toBe(
      "a",
    );
    expect(accountFor(digits, [], false)).toBeNull();
  });
});

describe("sorting payments", () => {
  const line = (id: string, over: Record<string, unknown> = {}) => ({
    bank_line_id: id,
    bank_account_id: "bank-1",
    bank_account_name: "Example savings",
    booking_date: "2026-04-02",
    value_date: null,
    amount: "100.0000",
    direction: "OUT",
    currency: "INR",
    description: "UPI/Corner Cafe/123",
    reference: null,
    payee: "Corner Cafe",
    row_version: 1,
    open_session_id: null,
    suggestion: null,
    recorded_entry: null,
    rule_suggestion: null,
    payment_suggestions: [],
    ...over,
  });
  const nothingOpen = () => {
    server.reads["receivables/list_open_items"] = page([]);
    server.reads["payables/list_open_items"] = page([]);
    server.reads["commercial/list_contacts"] = page([]);
  };

  it("files all of a shop's payments with one answer, and remembers it", async () => {
    nothingOpen();
    server.reads["banking/review_queue"] = page([
      line("l1"),
      line("l2", { amount: "50.5000" }),
      line("l3", { payee: "Asha", description: "UPI/Asha/9" }),
    ]);
    server.answer = ({ operation }) =>
      receipt("SUCCEEDED", {
        result:
          operation === "banking.rule.upsert"
            ? { rule_id: "r1", row_version: 1 }
            : {
                lines: [{ outcome: "CATEGORISED" }, { outcome: "CATEGORISED" }],
              },
      });
    mountScreen(<ReviewScreen />);
    expect(await screen.findByText("3 payments left to sort")).toBeTruthy();
    expect(screen.getByText("−₹150.50")).toBeTruthy();
    fireEvent.press(screen.getByText("Corner Cafe"));
    fireEvent.press(await screen.findByText("Personal, not business"));
    fireEvent.press(screen.getByText("Sort all 2"));
    await waitFor(() => expect(server.sent).toHaveLength(2));
    expect(server.sent[0]).toMatchObject({
      operation: "banking.rule.upsert",
      payload: {
        direction: "OUT",
        text_op: "EQUALS",
        text_value: "Corner Cafe",
        account_id: "a-own",
        auto_apply: false,
      },
    });
    expect(server.sent[1]!.payload.lines).toEqual([
      { bank_line_id: "l1", rule_id: "r1", expected_rule_version: 1 },
      { bank_line_id: "l2", rule_id: "r1", expected_rule_version: 1 },
    ]);
  });

  it("files them one by one when it is not to be remembered", async () => {
    nothingOpen();
    server.reads["banking/review_queue"] = page([line("l1"), line("l2")]);
    mountScreen(<ReviewScreen />);
    fireEvent.press(await screen.findByText("Corner Cafe"));
    fireEvent.press(await screen.findByText("Travel"));
    fireEvent.press(
      screen.getByRole("switch", { name: "Do this for Corner Cafe next time" }),
    );
    fireEvent.press(screen.getByText("Sort all 2"));
    await waitFor(() => expect(server.sent).toHaveLength(2));
    expect(server.sent.map((c) => c.operation)).toEqual([
      "banking.line.categorize",
      "banking.line.categorize",
    ]);
  });

  it("links money in to its invoice: the receipt is recorded, then matched", async () => {
    nothingOpen();
    server.reads["receivables/list_open_items"] = page([
      {
        open_item_id: "oi1",
        document_number: "INV-0012",
        party_id: "p1",
        currency: "INR",
        open_amount: "500.0000",
      },
    ]);
    server.reads["banking/review_queue"] = page([
      line("l4", {
        direction: "IN",
        amount: "500.0000",
        payee: "Orbit Llp",
        description: "NEFT INV-0012",
      }),
    ]);
    server.answer = ({ operation }) =>
      receipt("SUCCEEDED", {
        result:
          operation === "payments.receipt.record" ? { journal_id: "j1" } : {},
      });
    mountScreen(<ReviewScreen />);
    expect(await screen.findByText("Invoice INV-0012")).toBeTruthy();
    expect(screen.getByText("Its number is in the payment")).toBeTruthy();
    fireEvent.press(screen.getByText("Yes, link them"));
    await waitFor(() => expect(server.sent).toHaveLength(2));
    expect(server.sent[0]).toMatchObject({
      operation: "payments.receipt.record",
      payload: {
        party_id: "p1",
        funding_account_id: "a-bank",
        accounting_date: "2026-04-02",
        amount: "500.0000",
        targets: [{ open_item_id: "oi1", amount: "500.0000" }],
      },
    });
    expect(server.sent[1]!.payload).toMatchObject({
      bank_line_id: "l4",
      match_journal_id: "j1",
    });
  });

  it("moves a wrong link to the payments still to sort", async () => {
    nothingOpen();
    server.reads["payables/list_open_items"] = page([
      {
        open_item_id: "oi2",
        document_number: "B-77",
        party_id: "p2",
        currency: "INR",
        open_amount: "100.0000",
      },
    ]);
    server.reads["banking/review_queue"] = page([line("l1")]);
    mountScreen(<ReviewScreen />);
    fireEvent.press(await screen.findByText("No"));
    expect(await screen.findByText("What were these for?")).toBeTruthy();
    expect(screen.queryByText("Yes, link them")).toBeNull();
    await act(async () => undefined);
    expect(server.sent).toHaveLength(0);
  });
});
