//! The lists and flows of the standard layout (requirements 3.1, 4.2 to 4.5)
//! against the API contract in `.kiro/specs/standard-layout/design.md`.

import React from "react";
import { fireEvent, screen, waitFor } from "@testing-library/react-native";
import { financeV2Api, type ExecutionResult } from "@finops/api-client";

import { fetchMatch } from "../src/lib/payments";
import {
  listWithStatus,
  reviewQueue,
  statusTotals,
  bankAccountSummaries,
  type ReviewLine,
  type StatusDocument,
} from "../src/lib/standard";
import { ReviewScreen } from "../src/screens/banking/ReviewScreen";
import { QuickExpenseScreen } from "../src/screens/expenses/QuickExpenseScreen";
import { StatusDocumentList } from "../src/screens/money/StatusDocumentList";
import { mountScreen, stopQueries } from "../test-support/mount";

const mockPush = jest.fn();
const mockBack = jest.fn();
jest.mock("expo-router", () => ({
  useRouter: () => ({
    push: mockPush,
    back: mockBack,
    replace: jest.fn(),
    canGoBack: () => true,
  }),
  useLocalSearchParams: () => ({}),
}));
jest.mock("../src/components/shell", () => ({
  ScreenShell: ({ children }: { children: React.ReactNode }) => children,
}));
jest.mock("../src/components/date-field", () => ({ DateField: () => null }));
jest.mock("../src/lib/ui-hooks", () => ({
  useActiveTenant: () => "fixture-tenant",
  queryError: (e: Error) => e.message,
  shortDate: (iso: string) => iso,
}));
jest.mock("../src/lib/finance", () => ({
  usePrimaryBook: () => ({ data: "book-1", isLoading: false }),
  listBookAccounts: jest.fn(async () => [
    {
      id: "acc-sales",
      account_number: "4000",
      account_name: "Sales",
      account_type: "Revenue",
      is_active: true,
      balance: "0.0000",
    },
    {
      id: "acc-office",
      account_number: "5000",
      account_name: "Office supplies",
      account_type: "Expense",
      is_active: true,
      balance: "0.0000",
    },
    {
      id: "acc-bank",
      account_number: "1000",
      account_name: "HDFC ledger",
      account_type: "Asset",
      is_active: true,
      balance: "0.0000",
    },
  ]),
}));
jest.mock("../src/screens/money/api", () => ({
  listCommercialContacts: jest.fn(async (kind: string) =>
    kind === "VENDOR"
      ? [{ id: "c1", party_id: "party-acme", name: "Acme Supplies" }]
      : [{ id: "c2", party_id: "party-zed", name: "Zed Traders" }],
  ),
}));
jest.mock("../src/lib/payments", () => ({
  fetchMatch: jest.fn(),
  matchNeedsDecision: (state: string) =>
    state === "PROPOSED" || state === "CONFIRMED",
}));
jest.mock("../src/lib/standard", () => ({
  ...jest.requireActual("../src/lib/standard"),
  bankAccountSummaries: jest.fn(),
  listWithStatus: jest.fn(),
  reviewQueue: jest.fn(),
  statusTotals: jest.fn(),
}));
jest.mock("../src/lib/documents", () => ({
  pickDocument: jest.fn(),
  uploadDocument: jest.fn(),
}));
jest.mock("../src/lib/money-out", () => ({ registerEvidence: jest.fn() }));

beforeEach(() => {
  jest.mocked(bankAccountSummaries).mockResolvedValue([
    {
      bank_account_id: "bank-1",
      display_name: "HDFC Current",
      currency: "INR",
      status: "ACTIVE",
      funding_account_id: "acc-bank",
      book_balance: "100.0000",
      to_review_count: 1,
    },
  ]);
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

const doc = (over: Partial<StatusDocument> = {}): StatusDocument => ({
  header_id: "h1",
  party_id: "party-zed",
  document_number: "INV-1",
  temporary_ref: "tmp",
  issue_date: "2026-11-01",
  due_date: "2026-11-15",
  currency: "INR",
  gross_total: "12345678901234567890.1234",
  display_status: "OVERDUE",
  outstanding_amount: "5.0000",
  ...over,
});

describe("the invoice and bill lists", () => {
  it("shows status filters with their totals, and each row's status in words", async () => {
    jest.mocked(statusTotals).mockResolvedValue([
      { currency: "INR", bucket: "OVERDUE", count: 2, total: "75.0000" },
      { currency: "INR", bucket: "VOID", count: 0, total: "0.0000" },
    ]);
    jest
      .mocked(listWithStatus)
      .mockResolvedValue({ items: [doc()], next_cursor: null });
    mountScreen(<StatusDocumentList kind="INVOICE" />);

    await screen.findByText("Zed Traders");
    expect(screen.getByText("2 · ₹75.00")).toBeTruthy();
    expect(
      screen.getByText("₹1,23,45,67,89,01,23,45,67,890.1234"),
    ).toBeTruthy();
    expect(screen.getByText("₹5.00 due")).toBeTruthy();
    // The status is words beside its picture, in the row and in the filter.
    expect(screen.getAllByText("Overdue").length).toBe(2);
    expect(screen.queryByText("Void")).toBeNull();
    expect(screen.queryByText("Awaiting approval")).toBeNull();

    fireEvent.press(screen.getByRole("button", { name: "Paid" }));
    await waitFor(() =>
      expect(jest.mocked(listWithStatus).mock.calls.at(-1)?.[0]).toMatchObject({
        kind: "INVOICE",
        bucket: "PAID",
      }),
    );
    fireEvent.press(await screen.findByText("Zed Traders"));
    expect(mockPush).toHaveBeenLastCalledWith("/money/invoices/h1");
  });

  it("shows a draft's amount from its lines, since its header is still zero", async () => {
    jest.mocked(statusTotals).mockResolvedValue([]);
    jest.mocked(listWithStatus).mockResolvedValue({
      items: [
        doc({
          status: "DRAFT",
          display_status: "DRAFT",
          gross_total: "0.0000",
          lines_gross_total: "250.0000",
          outstanding_amount: null,
        }),
      ],
      next_cursor: null,
    });
    mountScreen(<StatusDocumentList kind="INVOICE" />);
    expect(await screen.findByText("₹250.00")).toBeTruthy();
    expect(screen.queryByText("₹0.00")).toBeNull();
  });

  it("opens a bill by its bill id", async () => {
    jest.mocked(statusTotals).mockResolvedValue([]);
    jest.mocked(listWithStatus).mockResolvedValue({
      items: [
        doc({
          party_id: "party-acme",
          display_status: "AWAITING_APPROVAL",
          bill_id: "bill-9",
        }),
      ],
      next_cursor: null,
    });
    mountScreen(<StatusDocumentList kind="BILL" />);
    fireEvent.press(await screen.findByText("Acme Supplies"));
    expect(mockPush).toHaveBeenLastCalledWith("/money/bills/bill-9");
  });

  it("says it could not load and retries", async () => {
    jest.mocked(statusTotals).mockResolvedValue([]);
    jest
      .mocked(listWithStatus)
      .mockRejectedValueOnce(new Error("not here"))
      .mockResolvedValue({ items: [], next_cursor: null });
    mountScreen(<StatusDocumentList kind="BILL" />);
    await screen.findByText("not here");
    fireEvent.press(screen.getByText("Try again"));
    await screen.findByText("No bills yet");
  });
});

const line = (over: Partial<ReviewLine> = {}): ReviewLine => ({
  bank_line_id: "line-1",
  bank_account_id: "bank-1",
  bank_account_name: "HDFC Current",
  booking_date: "2026-11-18",
  value_date: "2026-11-18",
  amount: "450.0000",
  direction: "OUT",
  currency: "INR",
  description: "Card purchase",
  reference: null,
  payee: "Stationers",
  row_version: 1,
  open_session_id: null,
  suggestion: null,
  ...over,
});

const queue = (items: ReviewLine[]) =>
  jest.mocked(reviewQueue).mockResolvedValue({ items, next_cursor: null });

/** One payment on its own, with everything there is to say about it. */
const openAlone = async (payee: string) => {
  fireEvent.press(await screen.findByText(payee));
  fireEvent.press(await screen.findByText("More about this payment"));
  fireEvent.press(await screen.findByText("₹450.00"));
};

describe("Banking: sorting payments", () => {
  it("confirms a suggested match with the confirm and commit commands", async () => {
    queue([
      line({
        suggestion: { match_id: "m1", session_id: "s1", label: "Bill VB-9" },
      }),
    ]);
    jest.mocked(fetchMatch).mockResolvedValue({
      match_id: "m1",
      state: "PROPOSED",
      row_version: 3,
    } as never);
    const command = jest
      .spyOn(financeV2Api, "commandWithRecovery")
      .mockResolvedValueOnce(answer({ row_version: 4 }))
      .mockResolvedValueOnce(answer());
    mountScreen(<ReviewScreen />);
    await screen.findByText("Looks like Bill VB-9");
    fireEvent.press(
      screen.getByLabelText("Confirm match: Stationers, ₹450.00"),
    );
    await waitFor(() => expect(command).toHaveBeenCalledTimes(2));
    expect(command.mock.calls.map((c) => [c[0], c[1]])).toEqual([
      ["recon.match.confirm", { match_id: "m1", expected_version: 3 }],
      [
        "recon.match.commit",
        { match_id: "m1", expected_version: 4, accounting_date: null },
      ],
    ]);
    expect(command.mock.calls[0]?.[3]).toEqual({
      headers: { "x-book-id": "book-1" },
    });
  });

  it("categorizes a line only after a one-line confirmation, and shows a refusal", async () => {
    queue([line()]);
    const command = jest
      .spyOn(financeV2Api, "commandWithRecovery")
      .mockResolvedValueOnce(
        answer({}, { state: "DENIED", error_reason: "period_closed" }),
      )
      .mockResolvedValueOnce(answer({ journal_id: "j1" }));
    mountScreen(<ReviewScreen />);
    await openAlone("Stationers");
    fireEvent.press(await screen.findByLabelText("Account: Choose an account"));
    await screen.findByText("Office supplies");
    // The money's own account is not a category.
    expect(screen.queryByText("HDFC ledger")).toBeNull();
    fireEvent.press(screen.getByText("Office supplies"));
    // The sheet's own button; the row's behind it is named for its line.
    fireEvent.press(
      screen.getAllByRole("button", { name: "Categorize" }).at(-1)!,
    );
    expect(
      screen.getByText("Post ₹450.00 out to Office supplies?"),
    ).toBeTruthy();
    expect(command).not.toHaveBeenCalled();

    fireEvent.press(screen.getByRole("button", { name: "Confirm" }));
    await screen.findByText("That period is closed.");
    expect(command.mock.calls[0]?.[0]).toBe("banking.line.categorize");
    expect(command.mock.calls[0]?.[1]).toEqual({
      bank_line_id: "line-1",
      book_id: "book-1",
      account_id: "acc-office",
      memo: "Card purchase",
    });

    fireEvent.press(screen.getByRole("button", { name: "Confirm" }));
    await waitFor(() => expect(command).toHaveBeenCalledTimes(2));
    // A refusal is final for its key; trying again is a new attempt.
    expect(command.mock.calls[1]?.[2]).not.toBe(command.mock.calls[0]?.[2]);
  });

  const recorded = {
    journal_id: "j7",
    journal_number: 7,
    accounting_date: "2026-11-17",
    label: "Payment to Stationers",
  };

  it("matches a line already in the books without posting anything new", async () => {
    queue([line({ recorded_entry: recorded })]);
    const command = jest
      .spyOn(financeV2Api, "commandWithRecovery")
      .mockResolvedValue(answer({ journal_id: "j7" }));
    mountScreen(<ReviewScreen />);
    await screen.findByText(
      "Already in your books: Payment to Stationers · 2026-11-17",
    );
    expect(screen.queryByLabelText(/^Categorize:/)).toBeNull();
    fireEvent.press(screen.getByLabelText("Match: Stationers, ₹450.00"));
    await waitFor(() => expect(command).toHaveBeenCalledTimes(1));
    expect(command.mock.calls[0]?.[0]).toBe("banking.line.categorize");
    expect(command.mock.calls[0]?.[1]).toEqual({
      bank_line_id: "line-1",
      book_id: "book-1",
      match_journal_id: "j7",
    });
  });

  it("posts a second entry only after saying so, when it is not the same payment", async () => {
    queue([line({ recorded_entry: recorded })]);
    const command = jest
      .spyOn(financeV2Api, "commandWithRecovery")
      .mockResolvedValue(answer({ journal_id: "j8" }));
    mountScreen(<ReviewScreen />);
    fireEvent.press(
      await screen.findByLabelText("Not the same payment: Stationers, ₹450.00"),
    );
    fireEvent.press(await screen.findByLabelText("Account: Choose an account"));
    fireEvent.press(await screen.findByText("Office supplies"));
    fireEvent.press(screen.getByRole("button", { name: "Categorize" }));
    expect(
      screen.getByText(
        "Post a second entry of ₹450.00 out to Office supplies?",
      ),
    ).toBeTruthy();
    expect(command).not.toHaveBeenCalled();
    fireEvent.press(screen.getByRole("button", { name: "Confirm" }));
    await waitFor(() => expect(command).toHaveBeenCalledTimes(1));
    expect(command.mock.calls[0]?.[1]).toEqual({
      bank_line_id: "line-1",
      book_id: "book-1",
      account_id: "acc-office",
      memo: "Card purchase",
      confirm_separate_entry: true,
    });
  });

  it.each([
    [
      new Error("[FORBIDDEN] already_recorded:j7"),
      "This payment is already in the books. Close this and choose Match.",
    ],
    [
      new Error("[APPROVAL_REQUIRED] bill_needs_second_person"),
      "Someone else has to approve this bill. Enter it as a bill instead.",
    ],
  ])(
    "says a refused categorisation in plain words: %s",
    async (error, words) => {
      queue([line()]);
      jest.spyOn(financeV2Api, "commandWithRecovery").mockRejectedValue(error);
      mountScreen(<ReviewScreen />);
      await openAlone("Stationers");
      fireEvent.press(
        await screen.findByLabelText("Account: Choose an account"),
      );
      fireEvent.press(await screen.findByText("Office supplies"));
      fireEvent.press(
        screen.getAllByRole("button", { name: "Categorize" }).at(-1)!,
      );
      fireEvent.press(screen.getByRole("button", { name: "Confirm" }));
      await screen.findByText(words);
      expect(screen.queryByText(/already_recorded|bill_needs/)).toBeNull();
    },
  );

  it("says nothing waits when the queue is empty", async () => {
    queue([]);
    mountScreen(<ReviewScreen />);
    await screen.findByText("Nothing to sort");
  });
});

describe("a paid expense", () => {
  it("offers to enter it as a bill when someone else has to approve", async () => {
    jest
      .spyOn(financeV2Api, "commandWithRecovery")
      .mockRejectedValue(
        new Error("[APPROVAL_REQUIRED] bill_needs_second_person"),
      );
    mountScreen(<QuickExpenseScreen />);
    await screen.findByLabelText("Paid from: HDFC Current");
    fireEvent.changeText(screen.getByLabelText("Amount"), "10.0000");
    fireEvent.press(screen.getByRole("button", { name: "Continue" }));
    fireEvent.press(screen.getByLabelText("Category: Choose an account"));
    fireEvent.press(await screen.findByText("Office supplies"));
    fireEvent.press(screen.getByRole("button", { name: "Save expense" }));
    await screen.findByText(
      "Someone else has to approve this bill. Enter it as a bill instead.",
    );
    fireEvent.press(screen.getByRole("button", { name: "Enter as a bill" }));
    expect(mockPush).toHaveBeenLastCalledWith("/purchases/bills/new");
  });

  it("records the typed amount as text, from the only bank account", async () => {
    const command = jest
      .spyOn(financeV2Api, "commandWithRecovery")
      .mockResolvedValue(answer({ journal_id: "j1" }));
    mountScreen(<QuickExpenseScreen />);
    // With one account there is nothing to choose.
    await screen.findByLabelText("Paid from: HDFC Current");
    const save = () => screen.getByRole("button", { name: "Save expense" });
    const next = () => screen.getByRole("button", { name: "Continue" });
    fireEvent.changeText(screen.getByLabelText("Amount"), "0.0000");
    // Nothing was paid: there is no way on to Save.
    expect(next().props.accessibilityState?.disabled).toBe(true);
    fireEvent.press(next());
    expect(screen.queryByText("Save expense")).toBeNull();
    fireEvent.changeText(
      screen.getByLabelText("Amount"),
      "12345678901234567890.1234",
    );
    fireEvent.press(next());
    expect(save().props.accessibilityState?.disabled).toBe(true);
    fireEvent.press(screen.getByLabelText("Category: Choose an account"));
    fireEvent.press(await screen.findByText("Office supplies"));
    fireEvent.press(save());
    await waitFor(() => expect(command).toHaveBeenCalledTimes(1));
    expect(command.mock.calls[0]?.[0]).toBe("purchases.expense.record");
    expect(command.mock.calls[0]?.[1]).toEqual({
      book_id: "book-1",
      bank_account_id: "bank-1",
      expense_date: expect.stringMatching(/^\d{4}-\d{2}-\d{2}$/),
      currency: "INR",
      amount: "12345678901234567890.1234",
      account_id: "acc-office",
      memo: "Office supplies",
    });
    await waitFor(() => expect(mockBack).toHaveBeenCalled());
  });
});
