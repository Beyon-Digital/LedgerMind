//! Paying a vendor both ways, from prepare to the end, in the person's words:
//! a bank file waits for a payment run and is never recorded by hand; a payment
//! they make themselves goes to no account we know, says how it is paid, and is
//! recorded here. Whoever approves is first shown the account and the name a
//! file will state, or how it is paid and the reference.

import React from "react";
import { fireEvent, screen, waitFor } from "@testing-library/react-native";
import { QueryClient } from "@tanstack/react-query";
import { PAID_BY } from "@finops/api-client";

import {
  HAND_REFUSALS,
  givenReference,
  methodWords,
  stateWords,
  stepRefusal,
} from "../src/lib/payment-words";
import { purchaseKeys } from "../src/lib/purchases";
import { ApprovePaymentScreen } from "../src/screens/payments/ApprovePaymentScreen";
import { PaymentSentScreen } from "../src/screens/payments/PaymentSentScreen";
import { PaymentSettledScreen } from "../src/screens/payments/PaymentSettledScreen";
import { PaymentsScreen } from "../src/screens/payments/PaymentsScreen";
import { BillApprovedScreen } from "../src/screens/money-out/BillApprovedScreen";
import { PreparePaymentScreen } from "../src/screens/payments/PreparePaymentScreen";
import { ReleasePaymentScreen } from "../src/screens/payments/ReleasePaymentScreen";
import { mountScreen, stopQueries } from "../test-support/mount";
import { StandIn, page, receipt, type Sent } from "../test-support/stand-in";

const mockPush = jest.fn();
const mockReplace = jest.fn();
let mockParams: Record<string, string> = {};
jest.mock("expo-router", () => ({
  useRouter: () => ({
    push: mockPush,
    replace: mockReplace,
    canGoBack: () => true,
  }),
  useLocalSearchParams: () => mockParams,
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
jest.mock("../src/components/command-sheet", () => ({
  ...jest.requireActual("../src/components/command-sheet"),
  today: () => "2026-12-25",
}));
jest.mock("../src/lib/ui-hooks", () => ({
  ...jest.requireActual("../src/lib/ui-hooks"),
  useActiveTenant: () => "t1",
}));
jest.mock("../src/lib/finance", () => ({
  ...jest.requireActual("../src/lib/finance"),
  usePrimaryBook: () => ({ data: "book-1", isLoading: false }),
}));
let mockCurrency = "INR";
jest.mock("../src/lib/preferences", () => ({
  getEntityProfile: async () => ({ functional_currency: mockCurrency }),
}));

const server = new StandIn();
/** The one payment there is, as the server keeps it. */
let payment: Record<string, unknown> | null = null;
let preview: Record<string, unknown> = {};

const approval = () => ({
  approval_id: "ap-1",
  operation: "payments.release",
  source_kind: "payment_intents",
  source_id: "in-1",
  amount: "96000.0000",
  currency: "INR",
  state:
    payment?.lifecycle === "PREPARED"
      ? "REQUESTED"
      : payment?.lifecycle === "APPROVED"
        ? "APPROVED"
        : "CONSUMED",
  impact_preview: preview,
});

const obey = ({ operation, payload }: Sent) => {
  if (operation === "payments.prepare") {
    const file = payload.connector === "LIVE";
    const hand = {
      paid_by: payload.paid_by ?? null,
      paid_reference: payload.paid_reference ?? null,
    };
    payment = {
      intent_id: "in-1",
      book_id: "book-1",
      party_id: "v1",
      beneficiary_id: payload.beneficiary_id ?? null,
      connector: payload.connector,
      ...hand,
      value_date: payload.value_date,
      targets: payload.targets,
      total: "96000.0000",
      currency: "INR",
      approval_id: "ap-1",
      payment_id: null,
      lifecycle: "PREPARED",
      row_version: 1,
    };
    preview = {
      vendor_name: "Acme Supplies",
      payee_account: file ? "****9911" : null,
      payee_name: file ? "Acme Supplies Pvt Ltd" : null,
      payee_name_differs: false,
      connector: payload.connector,
      value_date: payload.value_date,
      ...hand,
      ...shown,
    };
    return receipt("SUCCEEDED", { result: { intent_id: "in-1" } });
  }
  if (operation === "payments.approve")
    payment!.lifecycle =
      payload.decision === "APPROVE" ? "APPROVED" : "REJECTED";
  if (operation === "payments.release") {
    payment!.lifecycle = "RELEASED_SANDBOX";
    payment!.payment_id = "pay-1";
    payment!.paid_reference ??= payload.paid_reference ?? null;
  }
  return receipt("SUCCEEDED", { result: { lifecycle: payment!.lifecycle } });
};
/** What the approver is shown, when a test changes it. */
let shown: Record<string, unknown> = {};

beforeEach(() => {
  jest.clearAllMocks();
  mockParams = {};
  mockCurrency = "INR";
  payment = null;
  shown = {};
  server.sent = [];
  server.answer = obey;
  server.reads = {
    "commercial/list_contacts": page([
      { id: "c1", party_id: "v1", name: "Acme Supplies" },
    ]),
    "payables/list_open_items": page([
      {
        open_item_id: "oi-1",
        party_id: "v1",
        document_number: "VB-1",
        currency: "INR",
        open_amount: "96000.0000",
        due_date: "2026-12-31",
        beneficiary_id: "ben-1",
        hold_state: "NONE",
      },
    ]),
    "payables/get_open_item": { document_number: "VB-1" },
    "commercial/list_beneficiaries": {
      items: [
        {
          beneficiary_id: "ben-1",
          label: "Main",
          currency: "INR",
          account_display: "****9911",
          details_stored: true,
        },
      ],
    },
    "banking/list_accounts": { items: [] },
    "treasury/list_cash_accounts": {
      cash_accounts: [
        {
          cash_account_id: "ca-1",
          cash_key: "Current account",
          account_id: "acc-1",
          currency: "INR",
        },
      ],
    },
    "settlements/get_intent": () => payment,
    "workflow/get_approval": () => approval(),
    "workflow/list_approvals": (_: unknown, url: URL) =>
      page(
        payment && approval().state === url.searchParams.get("state")
          ? [approval()]
          : [],
      ),
    "settlements/get_payment": () => ({
      method: payment?.paid_by ?? "MANUAL",
      reference: payment?.paid_reference ?? null,
      payment_id: "pay-1",
      settlement_id: "set-1",
      book_id: "book-1",
      journal_id: "j-1",
      channel: "SANDBOX",
      provider_ref: "sandbox:in-1",
      lifecycle: "POSTED",
      amount: "96000.0000",
      currency: "INR",
      accounting_date: "2026-12-25",
    }),
    "payables/list_allocations_for_settlement": page([
      {
        allocation_id: "al-1",
        open_item_id: "oi-1",
        kind: "APPLY",
        amount: "96000.0000",
        currency: "INR",
        accounting_date: "2026-12-25",
      },
    ]),
  };
  server.start();
});
afterEach(() => {
  stopQueries();
  server.stop();
});

/** Everything a person can read or hear on this screen. */
function said(): string {
  const words: string[] = [];
  const walk = (node: unknown): void => {
    if (typeof node === "string") words.push(node);
    else if (Array.isArray(node)) node.forEach(walk);
    else if (node && typeof node === "object") {
      const { props, children } = node as {
        props?: { accessibilityLabel?: string };
        children?: unknown;
      };
      if (props?.accessibilityLabel) words.push(props.accessibilityLabel);
      walk(children);
    }
  };
  walk(screen.toJSON());
  return words.join("\n");
}
const plain = () =>
  expect(said()).not.toMatch(
    /sandbox|\blive\b|connector|intent|beneficiary|in-1/i,
  );

let open: { unmount: () => void } | null = null;
const show = (Screen: React.ComponentType, params = {}) => {
  open?.unmount();
  stopQueries();
  mockParams = params;
  open = mountScreen(<Screen />);
};
afterEach(() => {
  open = null;
});
const button = (name: string) => screen.queryByRole("button", { name });
const press = async (name: string) =>
  fireEvent.press(await screen.findByRole("button", { name }));
const THIS = { intent: "in-1" };

const next = () => screen.getByRole("button", { name: "Continue" });
const onTo = async (question: RegExp | string) => {
  await waitFor(() => expect(next()).toBeEnabled());
  fireEvent.press(next());
  await screen.findByText(question);
};
/** From how it is paid to the end, and prepares it. */
const prepare = async () => {
  await onTo("When will it be paid?");
  await onTo("Is this right?");
  await waitFor(() => expect(button("Prepare payment")).toBeEnabled());
  await press("Prepare payment");
};
const pickBill = async () => {
  show(PreparePaymentScreen);
  fireEvent.press(await screen.findByText("Acme Supplies"));
  await onTo("Which bills?");
  fireEvent.press(await screen.findByText("VB-1"));
  await onTo("How will it be paid?");
  await screen.findByText(
    mockCurrency === "INR" ? "Main · ****9911" : "Paid by",
  );
};
const isChosen = (title: string) =>
  screen.getByRole("button", { name: new RegExp(`^${title}|${title}`) }).props
    .accessibilityState.selected;

describe("paying with a bank file", () => {
  it("is the usual way, waits for a payment run, and is never recorded by hand", async () => {
    await pickBill();
    expect(isChosen("Pay with a bank file")).toBe(true);
    expect(isChosen("I’ll pay it myself")).toBe(false);
    plain();
    await prepare();
    await waitFor(() =>
      expect(mockReplace).toHaveBeenCalledWith("/payments/approve?intent=in-1"),
    );
    expect(server.sent[0]!.payload).toMatchObject({
      connector: "LIVE",
      beneficiary_id: "ben-1",
      funding_account_id: "acc-1",
      value_date: "2026-12-25",
      targets: [{ open_item_id: "oi-1", amount: "96000.0000" }],
    });

    show(ApprovePaymentScreen, THIS);
    expect(await screen.findByText("Pay Acme Supplies")).toBeTruthy();
    expect(screen.getAllByText("₹96,000.00").length).toBeGreaterThan(0);
    expect(screen.getByText("****9911")).toBeTruthy();
    expect(screen.getByText("Acme Supplies Pvt Ltd")).toBeTruthy();
    expect(screen.queryByText("This is not the vendor’s name") === null).toBe(
      true,
    );
    plain();
    await press("Approve");
    expect(
      await screen.findByText("Payment runs are made on the web."),
    ).toBeTruthy();
    expect(screen.getByText("Waiting for a payment run")).toBeTruthy();
    expect(mockReplace).toHaveBeenCalledTimes(1);
    expect(button("Record payment")).toBeNull();

    // Not from a link to that step, either.
    show(ReleasePaymentScreen, THIS);
    await screen.findByText("Payment runs are made on the web.");
    expect(button("Record payment")).toBeNull();
    plain();

    show(PaymentsScreen);
    expect(await screen.findByText("Waiting for a payment run")).toBeTruthy();
    expect(screen.queryByText("To record") === null).toBe(true);
    fireEvent.press(screen.getByText("Pay Acme Supplies"));
    expect(mockPush).toHaveBeenLastCalledWith("/payments/approve?intent=in-1");

    // The run is exported on the web, and the statement shows it paid.
    payment!.lifecycle = "RELEASED_TO_FILE";
    show(ApprovePaymentScreen, THIS);
    expect(await screen.findByText("In a bank file")).toBeTruthy();
    expect(button("Approve")).toBeNull();
    expect(button("Record payment")).toBeNull();
    payment!.lifecycle = "PAID";
    payment!.payment_id = "pay-1";
    show(PaymentSentScreen, THIS);
    expect(await screen.findByText("Payment recorded")).toBeTruthy();
    expect(screen.getByText("Paid")).toBeTruthy();
    expect(server.sent.map((s) => s.operation)).toEqual([
      "payments.prepare",
      "payments.approve",
    ]);
  });
});

describe("paying it myself", () => {
  it("is recorded after it is approved, and shows what it settled", async () => {
    await pickBill();
    fireEvent.press(screen.getByText("I’ll pay it myself"));
    expect(isChosen("I’ll pay it myself")).toBe(true);
    // It goes to no account, and nobody has said how yet.
    expect(screen.queryByText("Main · ****9911") === null).toBe(true);
    expect(screen.getByText("Still needed: how it’s paid")).toBeTruthy();
    expect(next()).toBeDisabled();
    fireEvent.press(screen.getByText("Cheque"));
    expect(screen.getByText("Still needed: cheque number")).toBeTruthy();
    expect(next()).toBeDisabled();
    fireEvent.changeText(screen.getByLabelText("Cheque number"), " 000412 ");
    await waitFor(() => expect(next()).toBeEnabled());
    plain();
    await prepare();
    await waitFor(() => expect(mockReplace).toHaveBeenCalled());
    expect(server.sent[0]!.payload).toMatchObject({
      connector: "SANDBOX",
      paid_by: "CHEQUE",
      paid_reference: "000412",
    });
    expect(server.sent[0]!.payload).not.toHaveProperty("beneficiary_id");

    show(PaymentsScreen);
    expect(await screen.findByText(/Cheque 000412/)).toBeTruthy();

    show(ApprovePaymentScreen, THIS);
    expect(await screen.findByText("Pay Acme Supplies")).toBeTruthy();
    expect(screen.getByText("Cheque")).toBeTruthy();
    expect(screen.getByText("Cheque number")).toBeTruthy();
    expect(screen.getByText("000412")).toBeTruthy();
    // No file, so no account and no name in one.
    expect(screen.queryByText("Pay to") === null).toBe(true);
    expect(screen.queryByText("Name in the bank file") === null).toBe(true);
    plain();
    await press("Approve");
    await waitFor(() =>
      expect(mockReplace).toHaveBeenLastCalledWith(
        "/payments/release?intent=in-1",
      ),
    );

    show(PaymentsScreen);
    expect(await screen.findByText("To record")).toBeTruthy();
    fireEvent.press(screen.getByText("Pay Acme Supplies"));
    expect(mockPush).toHaveBeenLastCalledWith("/payments/release?intent=in-1");

    show(ReleasePaymentScreen, THIS);
    expect(await screen.findByText(/No money is sent/)).toBeTruthy();
    // It was given once, and is not asked for again.
    expect(screen.queryByPlaceholderText("Optional") === null).toBe(true);
    plain();
    await press("Record payment");
    await waitFor(() =>
      expect(mockReplace).toHaveBeenLastCalledWith(
        "/payments/sent?intent=in-1",
      ),
    );
    expect(server.sent.at(-1)).toMatchObject({
      operation: "payments.release",
      payload: {
        intent_id: "in-1",
        book_id: "book-1",
        accounting_date: "2026-12-25",
      },
    });
    expect(server.sent.at(-1)!.payload).not.toHaveProperty("paid_reference");

    show(PaymentSentScreen, THIS);
    expect(await screen.findByText("Payment recorded")).toBeTruthy();
    expect(screen.getByText("000412")).toBeTruthy();
    plain();
    show(PaymentSettledScreen, THIS);
    expect(await screen.findByText("What it settled")).toBeTruthy();
    expect(await screen.findByText("VB-1")).toBeTruthy();
    expect(screen.getByText("Cheque")).toBeTruthy();
    expect(screen.getByText("000412")).toBeTruthy();
    plain();
  });

  it("takes a reference when it is recorded, if it had none", async () => {
    await pickBill();
    fireEvent.press(screen.getByText("I’ll pay it myself"));
    // A cheque's number is no transfer's reference.
    fireEvent.press(screen.getByText("Cheque"));
    fireEvent.changeText(screen.getByLabelText("Cheque number"), "000412");
    fireEvent.press(screen.getByText("UPI"));
    expect(screen.getByLabelText("UPI reference").props.value).toBe("");
    await prepare();
    await waitFor(() => expect(mockReplace).toHaveBeenCalled());
    expect(server.sent[0]!.payload).toMatchObject({
      paid_by: "UPI",
      paid_reference: null,
    });
    payment!.lifecycle = "APPROVED";
    show(ReleasePaymentScreen, THIS);
    const field = await screen.findByLabelText("UPI reference");
    expect(field.props.maxLength).toBe(64);
    fireEvent.changeText(field, " 4521 ");
    await press("Record payment");
    await waitFor(() =>
      expect(server.sent.at(-1)!.payload.paid_reference).toBe("4521"),
    );
    show(PaymentSettledScreen, THIS);
    expect(await screen.findByText("UPI reference")).toBeTruthy();
    expect(screen.getByText("4521")).toBeTruthy();
  });

  it("refreshes what waits, the bills and the payments made", async () => {
    const stale = jest.spyOn(QueryClient.prototype, "invalidateQueries");
    const refreshed = () =>
      stale.mock.calls.map(([filters]) => JSON.stringify(filters?.queryKey));
    await pickBill();
    fireEvent.press(screen.getByText("I’ll pay it myself"));
    fireEvent.press(screen.getByText("Cash"));
    await prepare();
    await waitFor(() => expect(mockReplace).toHaveBeenCalled());
    expect(refreshed().join()).toContain('"approvals"]');
    stale.mockClear();
    payment!.lifecycle = "APPROVED";
    show(ReleasePaymentScreen, THIS);
    await press("Record payment");
    await waitFor(() => expect(mockReplace).toHaveBeenCalledTimes(2));
    expect(refreshed()).toContain(JSON.stringify(purchaseKeys.moneyOut("t1")));
    expect(JSON.stringify(purchaseKeys.payments("t1"))).toContain(
      JSON.stringify(purchaseKeys.moneyOut("t1")).slice(0, -1),
    );
    stale.mockRestore();
  });

  it("reads a payment again when another reference was given first", async () => {
    obey({
      operation: "payments.prepare",
      key: "k",
      payload: {
        connector: "SANDBOX",
        paid_by: "CASH",
        value_date: "2026-12-25",
        targets: [],
      },
    });
    payment!.lifecycle = "APPROVED";
    show(ReleasePaymentScreen, THIS);
    fireEvent.changeText(await screen.findByLabelText("Reference"), "V-2");
    server.answer = () => {
      payment!.paid_reference = "V-1";
      return receipt("DENIED", {
        error_reason: "paid_reference_already_given",
      });
    };
    await press("Record payment");
    expect(
      await screen.findByText(HAND_REFUSALS.paid_reference_already_given),
    ).toBeTruthy();
    expect(await screen.findByText("V-1")).toBeTruthy();
    expect(screen.queryByLabelText("Reference") === null).toBe(true);
    // What is on screen now is what is sent.
    server.answer = obey;
    await press("Record payment");
    await waitFor(() => expect(mockReplace).toHaveBeenCalled());
    expect(server.sent.at(-1)!.payload).not.toHaveProperty("paid_reference");
  });

  it("is the only way in another currency", async () => {
    mockCurrency = "USD";
    await pickBill();
    await waitFor(() =>
      expect(screen.queryByText("Pay with a bank file") === null).toBe(true),
    );
    expect(isChosen("I’ll pay it myself")).toBe(true);
  });
});

describe("the steps", () => {
  it("show every answer at the end, and keep them on the way back", async () => {
    await pickBill();
    fireEvent.press(screen.getByLabelText("Back"));
    fireEvent.changeText(screen.getByLabelText("Amount for VB-1"), "nine");
    expect(next()).toBeDisabled();
    fireEvent.changeText(screen.getByLabelText("Amount for VB-1"), "500.5");
    await onTo("How will it be paid?");
    fireEvent.press(screen.getByText("I’ll pay it myself"));
    fireEvent.press(screen.getByText("Cheque"));
    fireEvent.changeText(screen.getByLabelText("Cheque number"), "000412");
    await onTo("When will it be paid?");
    // With one account there is nothing to choose.
    expect(screen.getByText("Current account")).toBeTruthy();
    await onTo("Is this right?");
    for (const answer of ["Acme Supplies", "VB-1", "₹500.50", "000412"])
      expect(screen.getByText(answer)).toBeTruthy();
    plain();
    fireEvent.press(screen.getByLabelText(/^How it’s paid\./));
    expect(screen.getByLabelText("Cheque number").props.value).toBe("000412");
    fireEvent.press(screen.getByLabelText("Back"));
    expect(screen.getByLabelText("Amount for VB-1").props.value).toBe("500.5");
    expect(server.sent).toHaveLength(0);
  });

  it("go back to what was refused, with what was typed", async () => {
    server.answer = () =>
      receipt("DENIED", { error_reason: "cheque_number_required" });
    await pickBill();
    fireEvent.press(screen.getByText("I’ll pay it myself"));
    fireEvent.press(screen.getByText("Cheque"));
    fireEvent.changeText(screen.getByLabelText("Cheque number"), "000412");
    await prepare();
    expect(
      await screen.findByText(HAND_REFUSALS.cheque_number_required),
    ).toBeTruthy();
    expect(screen.getByLabelText("Cheque number").props.value).toBe("000412");
    const { key } = server.sent[0]!;
    // It was answered, so this is a new attempt.
    await press("Done");
    await press("Prepare payment");
    await waitFor(() => expect(server.sent).toHaveLength(2));
    expect(server.sent[1]!.key).not.toBe(key);
  });
});

describe("a vendor with no bank details", () => {
  const payees = (...items: Record<string, unknown>[]) => {
    server.reads["commercial/list_beneficiaries"] = {
      items: items.map((each, at) => ({
        beneficiary_id: `ben-${at + 1}`,
        label: `Account ${at + 1}`,
        currency: "INR",
        account_display: `****000${at + 1}`,
        ...each,
      })),
    };
  };
  const billNames = (beneficiary_id: string | null) => {
    const bills = server.reads["payables/list_open_items"] as {
      items: Record<string, unknown>[];
    };
    bills.items[0]!.beneficiary_id = beneficiary_id;
  };
  const posted = () => {
    server.reads["payables/get_bill"] = {
      bill: {
        bill_id: "b1",
        header_id: "h1",
        party_id: "v1",
        book_id: "book-1",
        open_item_id: "oi-1",
        vendor_reference: "VB-1",
        vendor_invoice_date: "2026-12-01",
        currency: "INR",
        declared_total: "96000.0000",
        lifecycle: "POSTED",
      },
      events: [],
    };
    server.reads["payables/get_schedule"] = null;
  };
  const fromBill = async () => {
    show(PreparePaymentScreen, { party: "v1", open_item: "oi-1" });
    // The vendor is known. The whole amount is there.
    expect((await screen.findByLabelText("Amount for VB-1")).props.value).toBe(
      "96000.0000",
    );
    await onTo("How will it be paid?");
    await screen.findByText("Paid by");
  };

  it("is paid from the bill, in cash", async () => {
    payees();
    billNames(null);
    posted();
    server.reads["payables/get_open_item"] = {
      open_item_id: "oi-1",
      document_number: "VB-1",
      lifecycle: "OPEN",
      hold_state: "NONE",
    };
    show(BillApprovedScreen, { id: "b1" });
    await press("Pay this bill");
    expect(mockPush).toHaveBeenLastCalledWith(
      "/payments/prepare?party=v1&open_item=oi-1",
    );

    await fromBill();
    // The reason a file cannot pay it.
    expect(isChosen("I’ll pay it myself")).toBe(true);
    expect(screen.getByText("No bank details")).toBeTruthy();
    fireEvent.press(screen.getByText("Pay with a bank file"));
    expect(isChosen("I’ll pay it myself")).toBe(true);
    fireEvent.press(screen.getByText("Cash"));
    await prepare();
    await waitFor(() => expect(mockReplace).toHaveBeenCalled());
    expect(server.sent[0]!.payload).toMatchObject({
      connector: "SANDBOX",
      paid_by: "CASH",
      paid_reference: null,
      targets: [{ open_item_id: "oi-1", amount: "96000.0000" }],
    });
  });

  it("is not offered to pay a bill that is settled or on hold", async () => {
    posted();
    for (const item of [
      { lifecycle: "SETTLED", hold_state: "NONE" },
      { lifecycle: "OPEN", hold_state: "HELD" },
    ]) {
      server.reads["payables/get_open_item"] = item;
      show(BillApprovedScreen, { id: "b1" });
      expect(
        await screen.findByRole("button", { name: "Go to payments" }),
      ).toBeTruthy();
      expect(button("Pay this bill")).toBeNull();
    }
  });

  it("says up front that an account's number is not stored", async () => {
    payees({ details_stored: false });
    await fromBill();
    expect(screen.getByText("Account number not stored")).toBeTruthy();
    await press("Add bank details");
    expect(mockPush).toHaveBeenLastCalledWith("/contacts/v1");
  });

  it("is paid with a file once the details are added", async () => {
    payees({ details_stored: false }, { details_stored: true });
    show(PreparePaymentScreen, { party: "v1", open_item: "oi-1" });
    await onTo("How will it be paid?");
    // The approver sees this account too.
    expect(await screen.findByText("Account 2 · ****0002")).toBeTruthy();
    expect(isChosen("Pay with a bank file")).toBe(true);
    await prepare();
    await waitFor(() =>
      expect(server.sent[0]?.payload.beneficiary_id).toBe("ben-2"),
    );
  });

  it("is never given one of two accounts by guess", async () => {
    payees({ details_stored: true }, { details_stored: true });
    billNames(null);
    await fromBill();
    expect(screen.getByText("The bill names no account")).toBeTruthy();
    expect(button("Add bank details")).toBeNull();
  });
});

describe("before approving", () => {
  const prepared = async (way: "LIVE" | "SANDBOX", over = {}) => {
    shown = over;
    obey({
      operation: "payments.prepare",
      key: "k",
      payload: { connector: way, value_date: "2026-12-25", targets: [] },
    });
    show(ApprovePaymentScreen, THIS);
    await screen.findByText("Pay Acme Supplies");
  };

  it("says plainly when the file will name somebody else", async () => {
    await prepared("LIVE", {
      payee_name: "R K Sharma",
      payee_name_differs: true,
    });
    const text = said();
    const warning = text.indexOf(
      "The bank file will pay R K Sharma, not Acme Supplies.",
    );
    expect(warning).toBeGreaterThan(-1);
    expect(text.lastIndexOf("Approve")).toBeGreaterThan(warning);
    expect(button("Approve")).toBeEnabled();
  });

  it("cannot approve what it was not shown, but can reject it", async () => {
    await prepared("LIVE", { payee_name: null });
    expect(screen.getByText(/Prepare it again/)).toBeTruthy();
    expect(button("Approve")).toBeDisabled();
    await press("Reject");
    await press("Confirm reject");
    await waitFor(() =>
      expect(mockReplace).toHaveBeenLastCalledWith("/payments"),
    );
    expect(server.sent[0]!.payload.decision).toBe("REJECT");
  });

  it("keeps the button off while the account cannot be read", async () => {
    obey({
      operation: "payments.prepare",
      key: "k",
      payload: { connector: "LIVE", value_date: "2026-12-25", targets: [] },
    });
    server.reads["workflow/get_approval"] = new Response(
      JSON.stringify({ error: { message: "down" } }),
      { status: 403 },
    );
    show(ApprovePaymentScreen, THIS);
    expect(
      await screen.findByText("Couldn’t load the account it is paid to."),
    ).toBeTruthy();
    expect(button("Approve")).toBeDisabled();
  });

  it("says why it was refused, and reads the payment again", async () => {
    await prepared("LIVE");
    server.answer = () =>
      receipt("DENIED", { error_reason: "beneficiary_moved" });
    await press("Approve");
    expect(
      await screen.findByText(
        "The payee’s bank details changed since this was prepared. Prepare it again.",
      ),
    ).toBeTruthy();
    expect(mockReplace).not.toHaveBeenCalled();
  });

  it("waits for the second person when one is not enough", async () => {
    await prepared("SANDBOX");
    server.answer = () =>
      receipt("SUCCEEDED", {
        result: { lifecycle: "PREPARED", pending: true },
      });
    await press("Approve");
    expect(
      await screen.findByText(/Somebody else has to approve it too/),
    ).toBeTruthy();
    expect(mockReplace).not.toHaveBeenCalled();
  });
});

describe("the words", () => {
  it("cover every refusal about a payee", () => {
    for (const reason of [
      "payee_details_not_in_vault",
      "payee_account_mismatch",
      "payee_name_not_shown",
      "payee_name_changed",
      "beneficiary_moved",
      "command:workflow:self_approval",
    ]) {
      const words = stepRefusal(new Error(reason));
      expect(words).not.toContain("_");
      expect(words).toMatch(/^[A-Z].*\.$/);
    }
    expect(stepRefusal(new Error("Something else"))).toBe("Something else");
  });

  it("cover every refusal of a payment made by hand", () => {
    for (const [reason, words] of Object.entries(HAND_REFUSALS)) {
      expect(stepRefusal(new Error(`command:forbidden:${reason}`))).toBe(words);
      expect(words).toMatch(/^[A-Z][^_]*\.$/);
    }
    for (const each of PAID_BY)
      expect(methodWords(each)).toMatch(/^(UPI|[A-Z][a-z ]+)$/);
    expect(methodWords("UPI")).toBe("UPI");
  });

  it("never name the server's own", () => {
    for (const lifecycle of [
      "PREPARED",
      "APPROVED",
      "RELEASED_SANDBOX",
      "RELEASED_TO_FILE",
      "PAID",
      "FILE_RETURNED",
      "RELEASE_DISABLED",
      "NEW_ONE",
    ])
      for (const way of ["file", "self"] as const)
        expect(stateWords(lifecycle, way)).not.toMatch(/sandbox|live|_/i);
    expect(methodWords("SANDBOX")).toBe("Recorded by hand");
    expect(methodWords("BANK_TRANSFER")).toBe("Bank transfer");
    expect(
      givenReference("intent:aaaaaaa1-0000-4000-8000-000000000000"),
    ).toBeNull();
    expect(givenReference("UTR9")).toBe("UTR9");
  });
});
