//! Actions the web had and the phone lacked, against a stand-in server: what
//! each one sends, and that nothing but a recorded success counts.

import React from "react";
import { Alert, type AlertButton } from "react-native";
import { act, fireEvent, screen, waitFor } from "@testing-library/react-native";
import {
  configureClientEnvironment,
  resetClientEnvironment,
} from "@finops/api-client";

import { claimSteps, runClaimStep } from "../src/lib/changes";
import {
  enableOptions,
  nextYearStart,
  reopenPeriod,
} from "../src/lib/setup-commands";
import { difference, isPositive, quantityOf } from "../src/lib/stock-moves";
import { OpenAccountSheet } from "../src/screens/banking/OpenAccountSheet";
import { ChecklistSetup, PeriodsCard } from "../src/screens/close/CloseSetup";
import { ClaimActions } from "../src/screens/expenses/ClaimActions";
import { ClaimsScreen } from "../src/screens/expenses/ClaimsScreen";
import { InventoryItemScreen } from "../src/screens/inventory/InventoryItemScreen";
import { ChangeInvoiceSheet } from "../src/screens/money/ChangeInvoiceSheet";
import { AgingReport } from "../src/screens/reports/AgingReport";
import { RegistrationsScreen } from "../src/screens/tax/RegistrationsScreen";
import { mountScreen, stopQueries } from "../test-support/mount";

const mockPush = jest.fn();
jest.mock("expo-router", () => ({
  useRouter: () => ({ push: mockPush, canGoBack: () => true }),
  useLocalSearchParams: () => ({ id: "item-1" }),
}));
jest.mock("../src/components/shell", () => {
  const { Pressable } = jest.requireActual("react-native");
  return {
    ScreenShell: ({
      headerActions,
      children,
    }: {
      headerActions?: { label: string; onPress: () => void }[];
      children: React.ReactNode;
    }) => (
      <>
        {(headerActions ?? []).map((a) => (
          <Pressable
            key={a.label}
            accessibilityLabel={a.label}
            onPress={a.onPress}
          />
        ))}
        {children}
      </>
    ),
  };
});
jest.mock("../src/components/ask-copilot-button", () => ({
  AskCopilotButton: () => null,
}));
jest.mock("../src/screens/inventory/ReorderRules", () => ({
  ReorderRules: () => null,
}));
jest.mock("../src/lib/ui-hooks", () => ({
  ...jest.requireActual("../src/lib/ui-hooks"),
  useActiveTenant: () => "t1",
  shortDate: (iso: string) => iso,
}));
jest.mock("../src/lib/finance", () => ({
  usePrimaryBook: () => ({ data: "book-1" }),
}));
jest.mock("../src/lib/bank-place", () => ({
  placeFor: async () => "acc-bank",
}));
jest.mock("../src/lib/base-currency", () => ({
  useBaseCurrency: () => "INR",
}));
jest.mock("../src/lib/preferences", () => ({
  getPreferences: async () => ({ country: "IN" }),
}));

type Sent = {
  operation: string;
  key: string;
  payload: Record<string, unknown>;
  book: string | null;
};
let sent: Sent[] = [];
let reads: Record<string, unknown> = {};
let answer: (command: Sent) => unknown = () => ({});

const receipt = (state: string, extra: Record<string, unknown> = {}) => ({
  receipt: {
    state,
    result: {},
    error_code: null,
    error_reason: null,
    ...extra,
  },
});

beforeEach(() => {
  sent = [];
  reads = {};
  answer = () => receipt("SUCCEEDED");
  configureClientEnvironment({
    apiBaseUrl: () => "https://books.test",
    getAccessToken: () => "token",
    getTenantId: () => "t1",
    registerAbortController: () => undefined,
    releaseAbortController: () => undefined,
    fetchImpl: (async (input: unknown, init?: RequestInit) => {
      const url = new URL(String(input));
      const operation = /\/commands\/([^/?]+)$/.exec(url.pathname)?.[1];
      if (operation) {
        const body = JSON.parse(String(init?.body)) as {
          idempotency_key: string;
          payload: Record<string, unknown>;
        };
        const command: Sent = {
          operation,
          key: body.idempotency_key,
          payload: body.payload,
          book: new Headers(init?.headers).get("x-book-id"),
        };
        sent.push(command);
        const out = answer(command);
        if (out instanceof Error) throw out;
        return new Response(JSON.stringify(out), { status: 200 });
      }
      const name = Object.keys(reads).find((key) => url.pathname.endsWith(key));
      return name
        ? new Response(JSON.stringify(reads[name]), { status: 200 })
        : new Response(JSON.stringify({ error: { message: "none" } }), {
            status: 404,
          });
    }) as unknown as typeof fetch,
  });
});
afterEach(() => {
  stopQueries();
  resetClientEnvironment();
  jest.restoreAllMocks();
  mockPush.mockClear();
});

/** Answers the platform's own dialog by pressing its action. */
const agree = () =>
  jest
    .spyOn(Alert, "alert")
    .mockImplementation((_title, _text, buttons?: AlertButton[]) => {
      act(() => buttons?.at(-1)?.onPress?.());
    });

describe("an issued invoice", () => {
  const target = { header_id: "h1", row_version: 4, book_id: "book-1" };
  const mount = (kind: "void" | "replace", onDone = jest.fn()) => {
    mountScreen(
      <ChangeInvoiceSheet
        kind={kind}
        reference="INV-0042"
        target={target}
        onClose={jest.fn()}
        onDone={onDone}
      />,
    );
    return onDone;
  };

  it("is voided with a reason, against the version on screen", async () => {
    const done = mount("void");
    expect(screen.getByText("Void INV-0042")).toBeTruthy();
    fireEvent.press(screen.getByText("Void invoice"));
    expect(sent).toHaveLength(0);
    fireEvent.changeText(screen.getByLabelText("Reason"), " Wrong customer ");
    fireEvent.press(screen.getByText("Void invoice"));
    await waitFor(() => expect(done).toHaveBeenCalledWith(null));
    expect(sent[0]).toMatchObject({
      operation: "commercial.document.void",
      book: "book-1",
      payload: {
        header_id: "h1",
        expected_version: 4,
        reason: "Wrong customer",
      },
    });
  });

  it("is replaced, and opens the draft that replaced it", async () => {
    answer = () =>
      receipt("SUCCEEDED", { result: { replacement_header_id: "h2" } });
    const done = mount("replace");
    fireEvent.changeText(screen.getByLabelText("Reason"), "Price");
    fireEvent.press(screen.getByText("Void and replace"));
    await waitFor(() => expect(done).toHaveBeenCalledWith("h2"));
  });

  it("says why it was refused, and does not count as done", async () => {
    answer = () => receipt("DENIED", { error_code: "PERIOD_CLOSED" });
    const done = mount("void");
    fireEvent.changeText(screen.getByLabelText("Reason"), "x");
    fireEvent.press(screen.getByText("Void invoice"));
    expect(await screen.findByText(/That period is closed/)).toBeTruthy();
    expect(done).not.toHaveBeenCalled();
  });
});

describe("an expense claim", () => {
  const claim = {
    claim_id: "c1",
    book_id: "book-1",
    report_date: "2026-12-20",
    planned_accounting_date: null,
    employee_header_id: "h9",
    card_header_id: null,
  };

  it("offers only what its state allows", () => {
    expect(claimSteps("SUBMITTED")).toEqual(["approve", "reject"]);
    expect(claimSteps("APPROVED")).toEqual(["post"]);
    expect(claimSteps("POSTED")).toEqual([]);
  });

  it("is approved after a confirmation", async () => {
    const asked = agree();
    mountScreen(
      <ClaimActions claim={claim} lifecycle="SUBMITTED" reference="EXP-7" />,
    );
    fireEvent.press(screen.getByText("Approve"));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(asked.mock.calls[0]![0]).toBe("Approve: EXP-7?");
    expect(sent[0]).toMatchObject({
      operation: "expenses.claim.decide",
      payload: { claim_id: "c1", decision: "APPROVE" },
    });
  });

  it("is rejected only with a reason", async () => {
    mountScreen(
      <ClaimActions claim={claim} lifecycle="SUBMITTED" reference="EXP-7" />,
    );
    fireEvent.press(screen.getByText("Reject"));
    fireEvent.changeText(screen.getByLabelText("Reason"), "No receipt");
    fireEvent.press(screen.getAllByText("Reject").at(-1)!);
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]!.payload).toEqual({
      claim_id: "c1",
      decision: "REJECT",
      reason: "No receipt",
    });
  });

  it("is posted against its document's version, read first", async () => {
    reads["/commercial/get_header"] = { row_version: 6 };
    await runClaimStep("post", claim, "", "key-1");
    expect(sent[0]).toMatchObject({
      operation: "expenses.claim.post",
      key: "key-1",
      payload: { accounting_date: "2026-12-20", expected_version: 6 },
    });
  });

  it("is listed with its person, amount and state", async () => {
    reads["/expenses/list_claims"] = {
      items: [
        {
          claim_id: "c1",
          employee_name: "Asha",
          claim_reference: "EXP-7",
          report_date: "2026-12-20",
          currency: "INR",
          lifecycle: "SUBMITTED",
          personal_total: "1200.5000",
          card_total: "0.0000",
          line_count: 2,
        },
      ],
      next_cursor: null,
    };
    mountScreen(<ClaimsScreen />);
    fireEvent.press(await screen.findByText("Asha"));
    expect(screen.getByText("₹1,200.50")).toBeTruthy();
    expect(mockPush).toHaveBeenCalledWith(
      "/tools/expense/c1/submitted?from=list",
    );
  });
});

describe("stock", () => {
  it("works out a difference exactly", () => {
    expect(difference("10", "7.5")).toBe("2.5");
    expect(difference("0.1", "0.3")).toBe("-0.2");
    expect(difference("5.000000", "5")).toBe("0");
    expect(difference("9007199254740993", "9007199254740992")).toBe("1");
    expect(quantityOf("1,250.5")).toBe("1250.5");
    expect(quantityOf("-1")).toBeNull();
    expect(quantityOf("abc")).toBeNull();
    expect(isPositive("0.000")).toBe(false);
  });

  const stockRoom = () => {
    reads["/inventory/get_item"] = {
      item_id: "item-1",
      sku: "W-1",
      name: "Widget",
      base_uom: "pcs",
      stock_policy: "TRACKED",
      lifecycle: "ACTIVE",
    };
    reads["/inventory/list_balances"] = {
      items: [
        {
          item_id: "item-1",
          warehouse_id: "w1",
          location_id: "l1",
          qty_physical: "12.000000",
          qty_reserved: "0",
          unit_cost: "10.0000",
          value: "120.0000",
          row_version: 9,
        },
      ],
    };
    reads["/inventory/list_movements"] = { items: [] };
    reads["/inventory/list_transfers"] = {
      items: [
        {
          transfer_id: "tr1",
          item_id: "item-1",
          from_warehouse_id: "w1",
          to_warehouse_id: "w2",
          qty_shipped: "5",
          qty_received: "2",
          qty_returned: "0",
          state: "IN_TRANSIT",
        },
      ],
    };
    reads["/inventory/list_warehouses"] = {
      items: [
        { warehouse_id: "w1", code: "M", name: "Main", lifecycle: "ACTIVE" },
        { warehouse_id: "w2", code: "N", name: "North", lifecycle: "ACTIVE" },
      ],
    };
    reads["/inventory/stock_defaults"] = {
      accounts: {
        inventory: null,
        cogs: null,
        stock_adjustment: { account_number: "5400" },
        grni: { account_number: "2150" },
      },
      costing_policy: { method: "WEIGHTED_AVERAGE", effective_from: "x" },
    };
  };

  it("is counted as a difference from the balance that was read", async () => {
    stockRoom();
    mountScreen(<InventoryItemScreen />);
    fireEvent.press(await screen.findByLabelText("Count stock"));
    fireEvent.changeText(screen.getByLabelText("Counted (pcs)"), "9.5");
    expect(screen.getByText("-2.5 pcs")).toBeTruthy();
    fireEvent.press(screen.getByText("Post count"));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]).toMatchObject({
      operation: "inventory.adjust",
      payload: {
        warehouse_id: "w1",
        location_id: "l1",
        qty_delta: "-2.5",
        kind: "QTY",
        offset_account_number: "5400",
        expected_balance_version: 9,
      },
    });
  });

  it("in transit shows what is left, and is received after a confirmation", async () => {
    stockRoom();
    const asked = agree();
    mountScreen(<InventoryItemScreen />);
    expect(await screen.findByText("Main to North")).toBeTruthy();
    fireEvent.press(screen.getByText("Receive"));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(asked.mock.calls[0]![0]).toBe("Receive 3 pcs at North?");
    expect(sent[0]).toMatchObject({
      operation: "inventory.transfer.receive",
      payload: { transfer_id: "tr1", qty: null },
    });
  });
});

describe("setting up", () => {
  it("opens a bank account with only its last four digits", async () => {
    mountScreen(<OpenAccountSheet open onClose={jest.fn()} />);
    fireEvent.changeText(screen.getByLabelText("Account name"), "HDFC Current");
    fireEvent.changeText(
      screen.getByLabelText("Last four digits"),
      "50100123456789",
    );
    fireEvent.press(screen.getByText("Add account"));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]!.payload).toMatchObject({
      account_key: "hdfc-current",
      currency: "INR",
      external_ref_masked: "****6789",
      // Without this nothing on its statements could be filed.
      ledger_account_id: "acc-bank",
    });
    expect(JSON.stringify(sent[0])).not.toContain("50100123456789");
  });

  it("saves the first close checklist with the checks chosen", async () => {
    mountScreen(<ChecklistSetup bookId="book-1" />);
    fireEvent.press(
      screen.getByRole("checkbox", { name: "No review items are waiting" }),
    );
    fireEvent.press(screen.getByText("Save checklist"));
    await waitFor(() => expect(sent).toHaveLength(1));
    const checks = sent[0]!.payload["checks"] as { check_key: string }[];
    expect(checks.map((check) => check.check_key)).toEqual([
      "ar-ap-tie-out",
      "suspense-review",
      "scheduled-postings",
      "control-findings",
    ]);
  });

  const closed = [
    {
      id: "p1",
      name: "November 2026",
      state: "CLOSED",
      start_date: "2026-11-01",
      end_date: "2026-12-01",
    },
  ] as never;

  it("asks for a reopen and waits when a person has to approve it", async () => {
    answer = () =>
      receipt("SUCCEEDED", { result: { approval_state: "PENDING" } });
    mountScreen(<PeriodsCard bookId="book-1" periods={closed} />);
    fireEvent.press(screen.getByText("Reopen November 2026"));
    fireEvent.changeText(screen.getByLabelText("Reason"), "Late bill");
    fireEvent.press(screen.getByText("Reopen"));
    expect(await screen.findByText(/Waiting for approval/)).toBeTruthy();
    expect(sent.map((command) => command.operation)).toEqual([
      "close.period.request_reopen",
    ]);
  });

  it("reopens with the approval it was given, asking afresh after a refusal", async () => {
    answer = ({ operation, payload }) =>
      receipt("SUCCEEDED", {
        result:
          operation === "close.period.reopen"
            ? {}
            : payload["request_nonce"] === 1
              ? { approval_state: "REJECTED" }
              : {
                  approval_state: "APPROVED",
                  approval_id: "a2",
                  expected_version: 3,
                  reason: "Late bill",
                },
      });
    expect(await reopenPeriod("book-1", "p1", "Late bill", "k")).toEqual({
      state: "reopened",
    });
    expect(sent.at(-1)).toMatchObject({
      operation: "close.period.reopen",
      payload: { approval_id: "a2", expected_version: 3, reason: "Late bill" },
    });
  });

  it("starts the next year where the last one ended", () => {
    expect(nextYearStart(closed)).toBe("2026-12-01");
    expect(nextYearStart([])).toBeNull();
  });

  const PACK = {
    pack_id: "gst.in",
    version: "2",
    display_name: "GST",
    registration_label: "GSTIN",
    account_roles: [],
    jurisdictions: [
      { id: "IN-MH", name: "Maharashtra", code_count: 9, codes: [] },
      { id: "US-CA", name: "California", code_count: 1, codes: [] },
    ],
  } as never;

  it("offers only this country's registrations that are not on yet", () => {
    expect(enableOptions([PACK], [], "IN").map((o) => o.label)).toEqual([
      "GST · Maharashtra",
    ]);
    expect(
      enableOptions(
        [PACK],
        [
          { pack_id: "gst.in", jurisdiction: "IN-MH", is_active: true },
        ] as never,
        "IN",
      ),
    ).toEqual([]);
  });

  it("turns a registration off after a confirmation that says what goes", async () => {
    reads["/tax/registrations"] = {
      can_configure: true,
      registrations: [
        {
          id: "r1",
          pack_id: "gst.in",
          pack_version: "2",
          jurisdiction: "IN-MH",
          registration_number: "27ABCDE1234F1Z5",
          account_map: {},
          is_active: true,
          display_name: "GST",
          active_code_count: 9,
          update_available: false,
        },
      ],
    };
    const asked = agree();
    mountScreen(<RegistrationsScreen />);
    fireEvent.press(await screen.findByText("Turn off"));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(asked.mock.calls[0]![0]).toBe(
      "Turn off GST · IN-MH and its 9 tax codes?",
    );
    expect(sent[0]).toMatchObject({
      operation: "tax.registration.disable",
      payload: { registration_id: "r1" },
    });
  });

  it("turns one on a step at a time, and says what it will do", async () => {
    reads["/tax/registrations"] = { can_configure: true, registrations: [] };
    reads["/tax/packs"] = { packs: [PACK] };
    mountScreen(<RegistrationsScreen />);
    fireEvent.press(await screen.findByText("Add registration"));
    expect(await screen.findByText("Where are you registered?")).toBeTruthy();
    // Nothing is chosen for the person.
    fireEvent.press(screen.getByText("Continue"));
    expect(screen.queryByText("What is your GSTIN?")).toBeNull();

    fireEvent.press(screen.getByText("GST · Maharashtra"));
    fireEvent.press(screen.getByText("Continue"));
    expect(await screen.findByText("What is your GSTIN?")).toBeTruthy();
    fireEvent.changeText(
      screen.getByLabelText("Registration number"),
      " 27ABCDE1234F1Z5 ",
    );
    fireEvent.press(screen.getByText("Continue"));
    expect(await screen.findByText("Turn it on?")).toBeTruthy();
    expect(screen.getByText("27ABCDE1234F1Z5")).toBeTruthy();
    expect(sent).toHaveLength(0);
    fireEvent.press(screen.getByText("Turn on"));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]).toMatchObject({
      operation: "tax.registration.enable",
      payload: {
        pack_id: "gst.in",
        jurisdiction: "IN-MH",
        registration_number: "27ABCDE1234F1Z5",
      },
    });
  });
});

describe("what is owed", () => {
  it("shows the server's totals and names who owes", async () => {
    reads["/reporting/ar_aging"] = {
      bucket_labels: ["CURRENT", "1-30"],
      totals: [
        {
          currency: "INR",
          item_count: 1,
          bucket_totals: ["0.0000", "5000.0000"],
          total: "5000.0000",
        },
      ],
      rows: [
        {
          open_item_id: "o1",
          party_id: "pt1",
          document_number: "INV-9",
          currency: "INR",
          residual_as_of: "5000.0000",
          due_date: "2026-12-01",
          days_overdue: 24,
          bucket: "1-30",
        },
      ],
      page: { next_cursor: null },
    };
    reads["/commercial/list_contacts"] = {
      items: [{ id: "x", party_id: "pt1", name: "Acme", kind: "CUSTOMER" }],
    };
    mountScreen(<AgingReport side="AR" offer={jest.fn()} />);
    expect(await screen.findByText("Acme")).toBeTruthy();
    expect(
      screen.getByText("INV-9 · Due 2026-12-01 · 24 days late"),
    ).toBeTruthy();
    expect(screen.getAllByText("₹5,000.00").length).toBeGreaterThan(1);
  });

  it("says when nothing is owed", async () => {
    reads["/reporting/ap_aging"] = { rows: [], totals: [], bucket_labels: [] };
    reads["/commercial/list_contacts"] = { items: [] };
    mountScreen(<AgingReport side="AP" offer={jest.fn()} />);
    expect(await screen.findByText("Nothing is owed")).toBeTruthy();
  });
});
