//! Paying a vendor both ways, from prepare to the end, in the person's words:
//! a bank file waits for a payment run and is never recorded by hand; a payment
//! they make themselves is recorded here. Whoever approves is first shown the
//! account and, for a file, the name it will state.

import React from "react";
import { fireEvent, screen, waitFor } from "@testing-library/react-native";

import {
  givenReference,
  methodWords,
  stateWords,
  stepRefusal,
} from "../src/lib/payment-words";
import { ApprovePaymentScreen } from "../src/screens/payments/ApprovePaymentScreen";
import { PaymentSentScreen } from "../src/screens/payments/PaymentSentScreen";
import { PaymentSettledScreen } from "../src/screens/payments/PaymentSettledScreen";
import { PaymentsScreen } from "../src/screens/payments/PaymentsScreen";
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
jest.mock("../src/components/shell", () => ({
  ScreenShell: ({ children }: { children: React.ReactNode }) => children,
}));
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
    payment = {
      intent_id: "in-1",
      book_id: "book-1",
      party_id: "v1",
      beneficiary_id: "ben-1",
      connector: payload.connector,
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
      payee_account: "****9911",
      payee_name: file ? "Acme Supplies Pvt Ltd" : null,
      payee_name_differs: false,
      connector: payload.connector,
      value_date: payload.value_date,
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
        },
      ],
    },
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
    "settlements/get_payment": {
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
    },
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

const pickBill = async () => {
  show(PreparePaymentScreen);
  fireEvent.press(await screen.findByText("Acme Supplies"));
  fireEvent.press(await screen.findByText("VB-1"));
  await screen.findByText("Main · ****9911");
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
    await waitFor(() => expect(button("Prepare payment")).toBeEnabled());
    await press("Prepare payment");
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
    await waitFor(() => expect(button("Prepare payment")).toBeEnabled());
    await press("Prepare payment");
    await waitFor(() => expect(mockReplace).toHaveBeenCalled());
    expect(server.sent[0]!.payload.connector).toBe("SANDBOX");

    show(ApprovePaymentScreen, THIS);
    expect(await screen.findByText("****9911")).toBeTruthy();
    // No file, so no name in one.
    expect(screen.queryByText("Name in the bank file") === null).toBe(true);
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

    show(PaymentSentScreen, THIS);
    expect(await screen.findByText("Payment recorded")).toBeTruthy();
    plain();
    show(PaymentSettledScreen, THIS);
    expect(await screen.findByText("What it settled")).toBeTruthy();
    expect(await screen.findByText("VB-1")).toBeTruthy();
    plain();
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
