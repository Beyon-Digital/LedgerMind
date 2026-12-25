//! The payment screens name the vendor, the bills and the bank account, never
//! an id, and say a payment is recorded: no bank connection exists, so none may
//! claim that money was sent.

import { cleanup, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it } from "vitest";
import { resetClientEnvironment } from "@finops/api-client";

import { clearWorkspace } from "../../lib/active-workspace";
import { data, done, json, mount, page, serve, type Call } from "../lists/testTransport";
import { ApprovePaymentPage } from "../payments/ApprovePage";
import { PaymentsPage } from "../payments/PaymentsPage";
import { PreparePaymentPage } from "../payments/PreparePage";
import { ReleasePaymentPage } from "../payments/ReleasePage";
import { PaymentSentPage } from "../payments/SentPage";
import { PaymentSettledPage } from "../payments/SettledPage";

const id = (n: number) => `${String(n).repeat(8)}-1111-4111-8111-111111111111`;
const INTENT = id(1);
const VENDOR = id(2);
const ITEM = id(3);
const ACCOUNT = id(4);
const PAYMENT = id(5);
const JOURNAL = id(6);
const APPROVAL = id(7);

const intent = (over: Record<string, unknown> = {}) => ({
  intent_id: INTENT,
  party_id: VENDOR,
  book_id: "book-1",
  currency: "INR",
  beneficiary_id: ACCOUNT,
  beneficiary_revision: 2,
  funding_account_id: id(8),
  value_date: "2026-12-20",
  connector: "SANDBOX",
  targets: [{ open_item_id: ITEM, amount: "4200.5000" }],
  total: "4200.5000",
  intent_digest: "deadbeefdeadbeef",
  approval_id: APPROVAL,
  effect_id: id(9),
  payment_id: null,
  lifecycle: "PREPARED",
  event_seq: 1,
  row_version: 1,
  ...over,
});
const approval = {
  approval_id: APPROVAL,
  operation: "payments.release",
  source_kind: "payment_intents",
  source_id: INTENT,
  amount: "4200.5000",
  currency: "INR",
  expires_at: "2026-12-30T00:00:00Z",
  state: "REQUESTED",
};
const openItem = {
  open_item_id: ITEM,
  party_id: VENDOR,
  document_number: "B-104",
  currency: "INR",
  open_amount: "4200.5000",
  due_date: "2026-12-18",
  beneficiary_id: ACCOUNT,
  lifecycle: "OPEN",
  hold_state: "NONE",
};

function world(extra: (call: Call) => Response | undefined = () => undefined) {
  return serve((call) => {
    const own = extra(call);
    if (own) return own;
    switch (call.name) {
      case "settlements/get_intent":
        return data(intent());
      case "workflow/get_approval":
        return data(approval);
      case "workflow/list_approvals":
        return page(call.url.searchParams.get("state") === "REQUESTED" ? [approval] : []);
      case "commercial/get_party":
        return data({ party_id: VENDOR, display_name: "Dune Logistics" });
      case "commercial/list_beneficiaries":
        return page([
          { beneficiary_id: ACCOUNT, label: "Main account", account_display: "****9911" },
        ]);
      case "payables/get_open_item":
        return data(openItem);
      default:
        return undefined;
    }
  });
}
const at = (address: string) => window.history.replaceState({}, "", address);

afterEach(() => {
  cleanup();
  clearWorkspace();
  resetClientEnvironment();
  at("/");
});

/** No id, whole or cut short, and none of the machinery's own words. */
function speaksPlainly() {
  const text = document.body.textContent ?? "";
  expect(text).not.toMatch(/[0-9a-f]{8}(-|…)/i);
  expect(text).not.toMatch(/sandbox|connector|\blive\b|digest|intent|beneficiary|effect/i);
  expect(text).not.toMatch(/moves money|bank confirms|awaiting bank/i);
}

it("lists who is paid, both waiting and approved", async () => {
  at("/app/money/payments");
  world((call) => (call.name === "workflow/list_approvals" ? page([{ ...approval }]) : undefined));
  mount(<PaymentsPage />);
  await waitFor(() => expect(screen.getAllByText("Pay Dune Logistics")).toHaveLength(2));
  speaksPlainly();
});

it("says only Payment when the vendor cannot be read, never an id", async () => {
  at("/app/money/payments");
  world((call) => (call.name === "commercial/get_party" ? json({ error: "no" }, 403) : undefined));
  mount(<PaymentsPage />);
  expect(await screen.findByText("Payment")).toBeVisible();
  expect(await screen.findByText("Dec 20, 2026")).toBeVisible();
  speaksPlainly();
});

it("shows an approver the vendor, the account and the bills", async () => {
  at(`/app/money/payments/approve?intent=${INTENT}&approval=${APPROVAL}`);
  world();
  mount(<ApprovePaymentPage />);
  expect(await screen.findByText("Pay Dune Logistics")).toBeVisible();
  expect(await screen.findByText("Main account · ****9911")).toBeVisible();
  expect(await screen.findByText("B-104")).toBeVisible();
  expect(screen.getByText("Dec 20, 2026")).toBeVisible();
  speaksPlainly();
});

it("says before recording that no money is sent, then records", async () => {
  at(`/app/money/payments/release?intent=${INTENT}`);
  const server = world((call) => {
    if (call.name === "settlements/get_intent") return data(intent({ lifecycle: "APPROVED" }));
    if (call.name === "payments.release") return done({ lifecycle: "RELEASED_SANDBOX" });
    return undefined;
  });
  mount(<ReleasePaymentPage />);
  expect(await screen.findByText("Pay Dune Logistics")).toBeVisible();
  expect(
    screen.getByText(
      "Records the payment and settles its bills. No money is sent: pay it from your bank.",
    ),
  ).toBeVisible();
  speaksPlainly();
  await userEvent.click(screen.getByRole("button", { name: "Record payment" }));
  await waitFor(() => expect(server.commands("payments.release")).toHaveLength(1));
  await waitFor(() => expect(window.location.pathname).toBe("/app/money/payments/sent"));
});

it("says a payment set up for a bank connection was not recorded", async () => {
  at(`/app/money/payments/release?intent=${INTENT}`);
  world((call) => {
    if (call.name === "settlements/get_intent")
      return data(intent({ lifecycle: "APPROVED", connector: "LIVE" }));
    if (call.name === "payments.release")
      return done({ lifecycle: "RELEASE_DISABLED", work_item_id: id(9) });
    return undefined;
  });
  mount(<ReleasePaymentPage />);
  await userEvent.click(await screen.findByRole("button", { name: "Record payment" }));
  expect(await screen.findByText(/bank connection that is not available/)).toBeVisible();
  expect(window.location.pathname).toBe("/app/money/payments/release");
});

it("ends on a recorded payment with its bills, then its journal entry", async () => {
  at(`/app/money/payments/sent?intent=${INTENT}`);
  const recorded = intent({ lifecycle: "RELEASED_SANDBOX", payment_id: PAYMENT });
  const answers = (call: Call) => {
    if (call.name === "settlements/get_intent") return data(recorded);
    if (call.name === "settlements/get_payment")
      return data({
        payment_id: PAYMENT,
        party_id: VENDOR,
        book_id: "book-1",
        currency: "INR",
        amount: "4200.5000",
        accounting_date: "2026-12-21",
        channel: "SANDBOX",
        provider_ref: `sandbox:${INTENT}`,
        settlement_id: id(9),
        journal_id: JOURNAL,
        unapplied_amount: null,
        lifecycle: "RECORDED",
      });
    if (call.name === "payables/list_allocations_for_settlement")
      return page([
        {
          allocation_id: id(8),
          open_item_id: ITEM,
          kind: "APPLY",
          amount: "4200.5000",
          currency: "INR",
          accounting_date: "2026-12-21",
        },
      ]);
    return undefined;
  };
  world(answers);
  mount(<PaymentSentPage />);
  expect(await screen.findByRole("heading", { name: "Payment recorded" })).toBeVisible();
  expect(await screen.findByText("B-104")).toBeVisible();
  speaksPlainly();
  await userEvent.click(screen.getByRole("button", { name: "View payment" }));
  expect(window.location.pathname).toBe("/app/money/payments/settled");
  cleanup();

  mount(<PaymentSettledPage />);
  expect(await screen.findByText("Dune Logistics · Dec 21, 2026")).toBeVisible();
  expect(await screen.findByText("B-104")).toBeVisible();
  expect(screen.getByRole("link", { name: "View entry" })).toHaveAttribute(
    "href",
    `/app/tools/journal/${JOURNAL}`,
  );
  speaksPlainly();
});

it("prepares without asking how, and sends the one way that can complete", async () => {
  at(`/app/money/payments/prepare?party=${VENDOR}`);
  const server = world((call) => {
    if (call.name === "commercial/list_contacts")
      return page([{ id: "c1", name: "Dune Logistics", is_active: true, party_id: VENDOR }]);
    if (call.name === "payables/list_open_items") return page([openItem]);
    if (call.name === "treasury/list_cash_accounts")
      return data({
        cash_accounts: [
          { cash_account_id: "ca", cash_key: "Main bank", account_id: "acc-9", currency: "INR" },
        ],
      });
    if (call.name === "payments.prepare") return done({ intent_id: INTENT });
    return undefined;
  });
  const user = userEvent.setup();
  mount(<PreparePaymentPage />);
  await user.click(await screen.findByRole("checkbox", { name: "Pay B-104" }));
  await user.click(screen.getByText("More details"));
  expect(screen.getByLabelText("Value date")).toBeInTheDocument();
  expect(screen.queryByRole("combobox", { name: "Connector" })).toBeNull();
  speaksPlainly();
  await user.click(screen.getByRole("button", { name: "Prepare payment" }));
  await waitFor(() => expect(server.commands("payments.prepare")).toHaveLength(1));
  expect(server.commands()[0]!.body!.payload).toMatchObject({
    party_id: VENDOR,
    connector: "SANDBOX",
    targets: [{ open_item_id: ITEM, amount: "4200.5000" }],
  });
});
