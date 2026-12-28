//! Bank rules, statement files, bill matching, the control accounts, stock
//! value, employees and AI credits on the phone: what each action sends, and
//! that a refusal is never shown as done.

import React, { useState } from "react";
import { act, fireEvent, screen, waitFor } from "@testing-library/react-native";
import { ApiError } from "@finops/api-client";

import { EmployeePicker } from "../src/components/employee-picker";
import {
  askError,
  creditLabel,
  isOut,
  signedCredits,
} from "../src/lib/ai-credits";
import type { Bill } from "../src/lib/money-out";
import { gapWords } from "../src/lib/open-reports";
import { handStatement } from "../src/lib/statement-file";
import { revaluation } from "../src/lib/stock-moves";
import { ImportStatementScreen } from "../src/screens/banking/ImportStatementScreen";
import { ReviewScreen } from "../src/screens/banking/ReviewScreen";
import { RevalueSheet } from "../src/screens/inventory/RevalueSheet";
import { BillMatchCard } from "../src/screens/money-out/BillMatch";
import { BillReviewScreen } from "../src/screens/money-out/BillReviewScreen";
import { TieOutReport } from "../src/screens/reports/TieOutReport";
import { mountScreen, stopQueries } from "../test-support/mount";
import { StandIn, page, receipt } from "../test-support/stand-in";

jest.mock("expo-router", () => ({
  useRouter: () => ({
    push: jest.fn(),
    replace: jest.fn(),
    canGoBack: () => true,
  }),
  useLocalSearchParams: () => ({ id: "bill-1" }),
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
jest.mock("../src/components/ask-copilot-button", () => ({
  AskCopilotButton: () => null,
}));
jest.mock("../src/lib/ui-hooks", () => ({
  ...jest.requireActual("../src/lib/ui-hooks"),
  useActiveTenant: () => "t1",
  shortDate: (iso: string) => iso,
}));
jest.mock("../src/lib/finance", () => ({
  usePrimaryBook: () => ({ data: "book-1" }),
}));
jest.mock("../src/lib/base-currency", () => ({
  useBaseCurrency: () => "INR",
}));
const mockFile = { base64: "" };
jest.mock("expo-file-system/legacy", () => ({
  cacheDirectory: "file:///cache/",
  readAsStringAsync: async () => mockFile.base64,
}));

const server = new StandIn();
beforeEach(() => {
  server.sent = [];
  server.reads = {
    "banking/account_summaries": page([
      {
        bank_account_id: "bank-1",
        display_name: "Current",
        currency: "INR",
        status: "ACTIVE",
        book_balance: "1.0000",
        funding_account_id: null,
        to_review_count: 1,
      },
    ]),
  };
  server.answer = () => receipt("SUCCEEDED", { result: {} });
  server.start();
});
afterEach(() => {
  stopQueries();
  server.stop();
});

describe("a line a bank rule covers", () => {
  const line = {
    bank_line_id: "line-1",
    bank_account_id: "bank-1",
    bank_account_name: "Current",
    booking_date: "2026-12-20",
    value_date: null,
    amount: "45.0000",
    direction: "OUT",
    currency: "INR",
    description: "Monthly charges",
    reference: null,
    payee: null,
    row_version: 3,
    open_session_id: null,
    suggestion: null,
    recorded_entry: null,
    rule_suggestion: {
      rule_id: "rule-1",
      name: "Bank charges",
      row_version: 7,
      account_id: "a1",
    },
  };
  const show = (patch: Record<string, unknown> = {}) => {
    server.reads["banking/review_queue"] = page([{ ...line, ...patch }]);
    server.reads["banking/list_rules"] = page([
      { rule_id: "rule-1", account_name: "Bank fees" },
    ]);
    mountScreen(<ReviewScreen />);
  };
  const accept = () => screen.findByLabelText(/^Accept Bank charges/);

  it("names the rule and its account, and is accepted at the version seen", async () => {
    server.answer = () =>
      receipt("SUCCEEDED", { result: { lines: [{ outcome: "CATEGORISED" }] } });
    show();
    expect(
      await screen.findByText("You usually file this as Bank fees"),
    ).toBeTruthy();
    fireEvent.press(await accept());
    await waitFor(() => expect(server.sent).toHaveLength(1));
    expect(server.sent[0]).toMatchObject({
      operation: "banking.rule.apply",
      payload: {
        book_id: "book-1",
        lines: [
          {
            bank_line_id: "line-1",
            rule_id: "rule-1",
            expected_rule_version: 7,
          },
        ],
      },
    });
  });

  it("says why a line was refused although the command went through", async () => {
    server.answer = () =>
      receipt("SUCCEEDED", {
        result: { lines: [{ outcome: "REFUSED", reason: "rule_changed" }] },
      });
    show();
    fireEvent.press(await accept());
    expect(
      await screen.findByText("The rule changed since this list was loaded."),
    ).toBeTruthy();
    fireEvent.press(await accept());
    await waitFor(() => expect(server.sent).toHaveLength(2));
    // It was answered, so this is a new attempt.
    expect(server.sent[1]!.key).not.toBe(server.sent[0]!.key);
  });

  it("gives way to an entry that is already in the books", async () => {
    show({
      recorded_entry: {
        journal_id: "j1",
        label: "Fee",
        accounting_date: "2026-12-20",
      },
    });
    expect(await screen.findByText("Match")).toBeTruthy();
    expect(screen.queryByText("Accept") === null).toBe(true);
  });
});

describe("a bill and its purchase order", () => {
  const bill = {
    bill_id: "bill-1",
    header_id: "h1",
    party_id: "v1",
    book_id: "book-1",
    vendor_reference: "INV-77",
    vendor_invoice_date: "2026-12-01",
    currency: "INR",
    declared_total: "100.0000",
    lifecycle: "APPROVED",
    duplicate_state: "NONE",
    planned_accounting_date: "2026-12-20",
    evidence_id: null,
    document_number: null,
  } as unknown as Bill;
  const waiting = {
    match_id: "m1",
    bill_id: "bill-1",
    status: "PENDING_TOLERANCE",
    vendor_reference: "INV-77",
    currency: "INR",
    breach_count: 1,
  };
  const reads = (price = "10.0000") => {
    Object.assign(server.reads, {
      "procurement/list_matches": page([]),
      "procurement/match_policy": {
        policy: { price_tolerance_pct: "5", qty_tolerance_pct: "0" },
      },
      "procurement/list_pos": page([
        {
          po_id: "po-1",
          po_ref: "PO-9",
          lifecycle: "RECEIVED",
          currency: "INR",
          committed_total: "100.0000",
          created_at: "2026-11-20",
        },
      ]),
      "procurement/list_po_lines": page([
        {
          po_line_id: "pl-1",
          description: "Widgets",
          net_received: "10",
          billed_qty: "0",
          unit_price: "10",
          uom_code: "EA",
        },
      ]),
      "procurement/list_receipt_lines": page([]),
      "commercial/list_lines": page([
        {
          line_id: "bl-1",
          ordinal: 1,
          description: "Widgets billed",
          quantity: "10.00000000",
          unit_price: price,
          source_line_ref: "po-line:pl-1",
        },
      ]),
    });
  };
  const openSheet = async () => {
    mountScreen(<BillMatchCard bill={bill} bookId="book-1" />);
    fireEvent.press(await screen.findByText("Match to purchase order"));
  };

  it("starts from the line the bill names, and sends the match", async () => {
    reads();
    await openSheet();
    expect(await screen.findByText("Inside the tolerance")).toBeTruthy();
    fireEvent.press(screen.getByText("Match bill"));
    await waitFor(() => expect(server.sent).toHaveLength(1));
    expect(server.sent[0]).toMatchObject({
      operation: "procurement.match.apply",
      payload: {
        bill_id: "bill-1",
        lines: [
          {
            bill_line_id: "bl-1",
            po_line_id: "pl-1",
            mode: "TWO_WAY",
            allocations: [],
          },
        ],
      },
    });
  });

  it("says beforehand that a match outside the tolerance will wait", async () => {
    reads("11.0000");
    await openSheet();
    expect(await screen.findByText("Outside the tolerance")).toBeTruthy();
    expect(screen.getByText(/ordered at .*10%/)).toBeTruthy();
    expect(screen.getByText("Send for approval")).toBeTruthy();
  });

  it("puts a refusal in words", async () => {
    reads();
    server.answer = () =>
      receipt("DENIED", { error_reason: "command:billable_exceeded:pl-1" });
    await openSheet();
    await screen.findByText("Inside the tolerance");
    fireEvent.press(screen.getByText("Match bill"));
    expect(await screen.findByText(/not enough received/)).toBeTruthy();
  });

  it("cannot be posted while its match waits", async () => {
    server.reads["payables/get_bill"] = { bill, events: [] };
    server.reads["procurement/list_matches"] = page([waiting]);
    server.reads["procurement/list_match_lines"] = page([]);
    mountScreen(<BillReviewScreen />);
    expect(
      await screen.findByText("Decide the purchase order match first."),
    ).toBeTruthy();
    fireEvent.press(screen.getByText("Post to the books"));
    expect(server.sent).toHaveLength(0);
    fireEvent.press(screen.getByText("Approve match"));
    await waitFor(() => expect(server.sent).toHaveLength(1));
    expect(server.sent[0]).toMatchObject({
      operation: "procurement.match.decide",
      payload: { match_id: "m1", decision: "APPROVE" },
    });
  });

  it("does not take a refused post for a posted bill", async () => {
    server.reads["payables/get_bill"] = { bill, events: [] };
    server.reads["procurement/list_matches"] = page([]);
    server.reads["commercial/get_header"] = { row_version: 4 };
    server.answer = () =>
      receipt("DENIED", { error_reason: "command:match_pending:m1" });
    mountScreen(<BillReviewScreen />);
    fireEvent.press(await screen.findByText("Post to the books"));
    expect(await screen.findByText(/waiting for a decision/)).toBeTruthy();
  });
});

describe("the control accounts", () => {
  it("are said to agree or differ, and what was not checked is named", async () => {
    const row = {
      side: "AR",
      currency: "INR",
      account_id: "a1",
      account_number: "1100",
      gl_balance: "500.0000",
      subledger_residual: "500.0000",
      settlement_held: "0.0000",
      difference: "0.0000",
    };
    server.reads["reporting/control_tie_out"] = {
      rows: [row, { ...row, side: "AP", difference: "-0.0100" }],
      gaps: [{ role: "AP_CONTROL", reason: "account_role:AP_CONTROL" }],
    };
    mountScreen(<TieOutReport offer={jest.fn()} />);
    expect(await screen.findByText(/Agrees/)).toBeTruthy();
    expect(screen.getByText(/Differs/)).toBeTruthy();
    expect(screen.getByText(/No account is set for what you owe/)).toBeTruthy();
    expect(
      gapWords({ role: "X", reason: "ambiguous_control_leg:9" }),
    ).not.toMatch(/ambiguous|:9/);
  });
});

describe("what stock is worth", () => {
  it("is worked out exactly, and never below zero", () => {
    expect(revaluation("-0.0001", "1200.0000")).toEqual({
      change: "-0.0001",
      after: "1199.9999",
    });
    expect(revaluation("-1200.0001", "1200.0000")).toHaveProperty("problem");
    expect(revaluation("0", "1200.0000")).toHaveProperty("problem");
    expect(revaluation("", "1200.0000")).toEqual({ problem: null });
  });

  it("changes by value alone, against the balance on screen", async () => {
    server.reads["inventory/stock_defaults"] = {
      accounts: { grni: null, stock_adjustment: { account_number: "5400" } },
      costing_policy: { method: "FIFO" },
    };
    mountScreen(
      <RevalueSheet
        item={{ item_id: "i1", name: "Bracket", base_uom: "pcs" } as never}
        balances={[
          {
            warehouse_id: "w1",
            location_id: null,
            qty_physical: "120.000000",
            value: "1200.0000",
            row_version: 9,
          } as never,
        ]}
        warehouseName={() => "Main"}
        open
        onClose={jest.fn()}
      />,
    );
    fireEvent.changeText(screen.getByLabelText("Change in value"), "-200");
    fireEvent.changeText(screen.getByLabelText("Reason"), "Damaged");
    await waitFor(() => {
      fireEvent.press(screen.getByText("Post change"));
      expect(server.sent).toHaveLength(1);
    });
    expect(server.sent[0]).toMatchObject({
      operation: "inventory.adjust",
      payload: {
        kind: "VALUE",
        qty_delta: null,
        value_delta: "-200.0000",
        offset_account_number: "5400",
        expected_balance_version: 9,
        reason: "Damaged",
      },
    });
  });
});

describe("the claimant of an expense", () => {
  it("can be added on the way, and is then chosen", async () => {
    server.reads["commercial/search_parties"] = page([]);
    server.answer = () => receipt("SUCCEEDED", { result: { party_id: "p9" } });
    const chosen = jest.fn();
    function Field() {
      const [value, setValue] = useState("");
      return (
        <EmployeePicker
          value={value}
          onChange={(id) => {
            chosen(id);
            setValue(id);
          }}
        />
      );
    }
    mountScreen(<Field />);
    fireEvent.press(await screen.findByLabelText("Add an employee"));
    fireEvent.changeText(screen.getByLabelText("Employee name"), "Asha Rao");
    fireEvent.press(screen.getByText("Add"));
    await waitFor(() => expect(chosen).toHaveBeenCalledWith("p9"));
    expect(server.sent[0]).toMatchObject({
      operation: "commercial.party.create",
      payload: { display_name: "Asha Rao", roles: ["PAYEE"], channels: [] },
    });
  });
});

describe("AI credits", () => {
  it("are empty only when the balance is and that is enforced", () => {
    expect(isOut({ balance: "0.000000", enforced: true })).toBe(true);
    expect(isOut({ balance: "-1.000000", enforced: true })).toBe(true);
    expect(isOut({ balance: "0.000001", enforced: true })).toBe(false);
    expect(isOut({ balance: "0.000000", enforced: false })).toBe(false);
  });

  it("are said in words", () => {
    expect(signedCredits("10.000000").startsWith("+")).toBe(true);
    expect(signedCredits("-1.250000").startsWith("+")).toBe(false);
    expect(
      creditLabel({ kind: "DEBIT", memo: null, purpose: "copilot.chat" }),
    ).toBe("Copilot chat");
    expect(askError(new ApiError(402, "forbidden", "x"))).toBe(
      "You are out of AI credits.",
    );
    expect(askError(new ApiError(500, "server", "Down"))).not.toMatch(
      /credits/,
    );
  });
});

describe("a statement file", () => {
  const give = (text: string, name = "december.csv") => {
    mockFile.base64 = Buffer.from(text).toString("base64");
    handStatement({ uri: "file:///cache/x", name });
  };

  it("is mapped, checked, looked at and only then imported", async () => {
    give("Posted,Narration,Withdrawal,Deposit\n20/12/2026,Fees,45.00,\n");
    server.reads["banking/list_staged_rows"] = page([
      {
        row_index: 1,
        status: "PARSED",
        booking_date: "2026-12-20",
        amount: "45.0000",
        currency: "INR",
        direction: "DEBIT",
        description: "Fees",
        reference: null,
        payee: null,
        parse_error: null,
      },
    ]);
    server.answer = ({ operation }) =>
      receipt("SUCCEEDED", {
        result:
          operation === "banking.import.stage"
            ? { import_id: "imp-1" }
            : operation === "banking.import.parse"
              ? { parsed: 1, malformed: 0 }
              : { committed: 1, deduplicated: 0, malformed: 0 },
      });
    mountScreen(<ImportStatementScreen />);
    expect(await screen.findByText("december.csv")).toBeTruthy();
    // Nothing is left to ask. The 20th can only be a day, so the file has said
    // how its dates look.
    expect(screen.getByText("Check file")).toBeTruthy();
    fireEvent.press(screen.getByText("Change how it is read"));
    expect(
      await screen.findByLabelText(
        "Dates look like: 31/03/2026 (day/month/year)",
      ),
    ).toBeTruthy();
    fireEvent.press(screen.getByText("Check file"));
    const go = await screen.findByText("Import 1 line");
    expect(server.sent.map((c) => c.operation)).toEqual([
      "banking.import.stage",
      "banking.import.parse",
    ]);
    expect(server.sent[0]!.payload).toMatchObject({
      bank_account_id: "bank-1",
      source_kind: "CSV",
      mapping: {
        amount_mode: "SPLIT",
        date_format: "%d/%m/%Y",
        columns: {
          booking_date: "Posted",
          debit: "Withdrawal",
          credit: "Deposit",
          description: "Narration",
        },
      },
      review: true,
    });
    fireEvent.press(go);
    expect(await screen.findByText("1 line imported")).toBeTruthy();
    expect(server.sent.at(-1)).toMatchObject({
      operation: "banking.import.commit",
      payload: { import_id: "imp-1" },
    });
  });

  it("asks for a column it cannot tell", async () => {
    give("When,What,How much\n");
    mountScreen(<ImportStatementScreen />);
    await screen.findByText("december.csv");
    fireEvent.press(screen.getByText("Continue"));
    expect(await screen.findByText("Choose the date column.")).toBeTruthy();
    await act(async () => fireEvent.press(screen.getByText("Check file")));
    expect(server.sent).toHaveLength(0);
  });

  it("asks which account and what the file leaves open, and keeps it on the way back", async () => {
    const [first] = (
      server.reads["banking/account_summaries"] as {
        items: Record<string, unknown>[];
      }
    ).items;
    server.reads["banking/account_summaries"] = page([
      first,
      { ...first, bank_account_id: "bank-2", display_name: "Savings" },
    ]);
    server.reads["banking/list_staged_rows"] = page([]);
    server.answer = () =>
      receipt("SUCCEEDED", { result: { import_id: "imp-1" } });
    // The 1st of February or the 2nd of January.
    give("Date,Narration,Amount\n01/02/2026,Fees,-45.00\n");
    mountScreen(<ImportStatementScreen />);
    fireEvent.press(await screen.findByText("Savings"));
    fireEvent.press(screen.getByText("Continue"));
    await screen.findByText("Is this the statement?");
    fireEvent.press(screen.getByText("Continue"));
    await screen.findByText("How is it written?");
    // Only the dates are in doubt; the rest is a press away.
    expect(screen.getByText("The first one is 01/02/2026")).toBeTruthy();
    expect(screen.queryByLabelText(/^Amount column/)).toBeNull();
    fireEvent.press(screen.getByLabelText("Everything else"));
    for (const label of [
      "Date column",
      "Amounts are in",
      "Amount column",
      "Description column",
      "Reference column",
      "Payee column",
      "Currency column",
      "Separator",
      "File type",
    ])
      expect(screen.getByLabelText(new RegExp(`^${label}`))).toBeTruthy();
    fireEvent.press(screen.getByText("31/03/2026 (day/month/year)"));
    fireEvent.press(screen.getByLabelText("Back"));
    fireEvent.press(screen.getByLabelText("Back"));
    await screen.findByText("Which account is it for?");
    fireEvent.press(screen.getByText("Continue"));
    fireEvent.press(await screen.findByText("Continue"));
    await screen.findByText("How is it written?");
    fireEvent.press(await screen.findByText("Check file"));
    await screen.findByText("Is this what it says?");
    expect(server.sent[0]!.payload).toMatchObject({
      bank_account_id: "bank-2",
      mapping: { date_format: "%d/%m/%Y", amount_mode: "SIGNED" },
    });
    // Looked at again and left as it was, it is not sent again.
    fireEvent.press(screen.getByLabelText("Back"));
    fireEvent.press(await screen.findByText("Check file"));
    await screen.findByText("Is this what it says?");
    expect(server.sent).toHaveLength(2);
    // Read another way, it is, with one more blank line at its end.
    fireEvent.press(screen.getByLabelText("Back"));
    fireEvent.press(await screen.findByText("03/31/2026 (month/day/year)"));
    fireEvent.press(screen.getByText("Check file"));
    await waitFor(() => expect(server.sent).toHaveLength(4));
    expect((server.sent[2]!.payload.content as number[]).length).toBe(
      (server.sent[0]!.payload.content as number[]).length + 1,
    );
  });

  it("says why the server refused it", async () => {
    give(":20:X\n:60F:C261201INR1,00\n", "x.txt");
    server.answer = () =>
      receipt("DENIED", { error_reason: "mt940_no_statement" });
    mountScreen(<ImportStatementScreen />);
    fireEvent.press(await screen.findByText("Check file"));
    expect(await screen.findByText(/not an MT940 file/)).toBeTruthy();
    // It goes to the file's type, which is what to change.
    expect(screen.getByText("How is it written?")).toBeTruthy();
    expect(screen.getByText("CAMT.053 file")).toBeTruthy();
    expect(server.sent[0]!.payload).toMatchObject({ source_kind: "MT940" });
  });
});
