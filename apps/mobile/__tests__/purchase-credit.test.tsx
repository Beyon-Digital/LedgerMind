//! What a paid expense or a bank line bought, and what becomes of its GST,
//! shown before anything is saved.

import React from "react";
import { fireEvent, screen, waitFor } from "@testing-library/react-native";

import {
  NOTHING_SAID,
  boughtFields,
  boughtProblem,
  creditOutcome,
  purchaseRefusal,
} from "../src/lib/purchase-facts";
import { heldBill, dropBill } from "../src/lib/purchases";
import { ReviewScreen } from "../src/screens/banking/ReviewScreen";
import { QuickExpenseScreen } from "../src/screens/expenses/QuickExpenseScreen";
import { BillNewScreen } from "../src/screens/purchases/BillNewScreen";
import { mountScreen, stopQueries } from "../test-support/mount";
import { StandIn, page, receipt } from "../test-support/stand-in";

const mockPush = jest.fn();
jest.mock("expo-router", () => ({
  useRouter: () => ({
    push: mockPush,
    back: jest.fn(),
    replace: jest.fn(),
    canGoBack: () => true,
  }),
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
  listBookAccounts: async () => [
    {
      id: "acc-1",
      account_number: "5300",
      account_name: "Travel",
      account_type: "EXPENSE",
      is_active: true,
    },
  ],
}));
jest.mock("../src/lib/preferences", () => ({
  getPreferences: async () => ({ country: "IN" }),
}));

const REASON = "Used only to carry goods for sale";
const credit = (over = {}) => ({
  eligibility: "UNREVIEWED",
  blocked: false,
  rule_key: null,
  reason: null,
  unevaluated: ["hsn_sac"],
  overridden: false,
  override_reason: null,
  ...over,
});
const preview = (over = {}) => ({
  makes: "BILL",
  currency: "INR",
  amount: "1180.0000",
  net: "1000.0000",
  tax_code: "GST18",
  tax: "180.0000",
  self_assessed: "0.0000",
  components: [],
  claimed: "0.0000",
  to_cost: "180.0000",
  cost: "1180.0000",
  why: "UNDECIDED",
  input_credit: credit(),
  ...over,
});
const claimed = (over = {}) =>
  preview({
    claimed: "180.0000",
    to_cost: "0.0000",
    cost: "1000.0000",
    why: "NO_RULE_BLOCKS",
    input_credit: credit({ eligibility: "ELIGIBLE" }),
    ...over,
  });

const server = new StandIn();
type Body = Record<string, unknown>;
/** What each preview was asked, and how it answers. */
const previews: Body[] = [];
let answer: (body: Body) => unknown = () => preview();

beforeEach(() => {
  jest.clearAllMocks();
  dropBill();
  previews.length = 0;
  answer = () => preview();
  server.sent = [];
  server.answer = () => receipt("SUCCEEDED", { result: {} });
  const asPreview = (body: Body) => {
    previews.push(body);
    return answer(body);
  };
  server.reads = {
    "banking/account_summaries": page([
      {
        bank_account_id: "b1",
        display_name: "Current account",
        currency: "INR",
        status: "ACTIVE",
        book_balance: "1.0000",
        funding_account_id: "acc-9",
        to_review_count: 1,
      },
    ]),
    "commercial/list_contacts": page([
      { id: "c1", party_id: "v1", name: "Acme Supplies" },
    ]),
    "commercial/list_catalog_items": page([
      {
        catalog_item_id: "i1",
        label: "Diesel van",
        sku: "VAN",
        hsn_sac: "8704",
      },
    ]),
    "tax/profile": {
      profile: {
        codes: [
          { code: "GST18", name: "GST 18%", is_active: true },
          { code: "OLD", name: "Old", is_active: false },
        ],
      },
    },
    "purchases/preview_expense": asPreview,
    "banking/preview_line": asPreview,
  };
  server.start();
});
afterEach(() => {
  stopQueries();
  server.stop();
});

const choose = async (field: string, option: string) => {
  fireEvent.press(await screen.findByLabelText(new RegExp(`^${field}`)));
  fireEvent.press(await screen.findByText(option));
};

describe("what is said about a purchase", () => {
  const vendor = "v1";
  it("needs a vendor, a whole code and a whole reason", () => {
    const said = { ...NOTHING_SAID, taxCode: "GST18" };
    expect(boughtProblem(NOTHING_SAID, "")).toBeNull();
    expect(boughtProblem(said, "")).toBe("vendor");
    expect(boughtProblem({ ...said, code: "996" }, vendor)).toBe("code");
    expect(
      boughtProblem(
        { ...said, answer: { outcome: "ELIGIBLE", reason: "Because" } },
        vendor,
      ),
    ).toBe("reason");
    expect(boughtProblem({ ...said, code: "996331" }, vendor)).toBeNull();
  });

  it("sends an item or a code, never both, and nothing without a tax code", () => {
    expect(boughtFields({ ...NOTHING_SAID, code: "8704" })).toEqual({});
    expect(
      boughtFields({
        taxCode: "GST18",
        itemId: "i1",
        code: "8704",
        answer: { outcome: "ELIGIBLE", reason: ` ${REASON} ` },
      }),
    ).toEqual({
      tax_code: "GST18",
      catalog_item_id: "i1",
      itc_override: { outcome: "ELIGIBLE", reason: REASON },
    });
  });

  it("says why in words, and what may be answered", () => {
    const words = (made: object, code = "") =>
      creditOutcome(made as never, { ...NOTHING_SAID, code }, "GST");
    expect(words(preview())).toMatchObject({
      undecided: true,
      change: "claim",
      why: expect.stringMatching(/until you say what was bought/),
    });
    expect(words(preview(), "9963")!.why).toMatch(/9963 is too short/);
    expect(
      words(
        preview({
          why: "RULE",
          input_credit: credit({
            eligibility: "INELIGIBLE",
            reason: "motor_vehicles",
          }),
        }),
      ),
    ).toMatchObject({
      undecided: false,
      why: "Not creditable: 17(5) motor vehicles. Added to the cost.",
    });
    expect(words(claimed())!.change).toBe("decline");
    // Nobody can claim under composition, or without credit rules.
    expect(words(preview({ why: "COMPOSITION" }))!.change).toBeNull();
    expect(
      words(claimed({ why: "NOT_CHECKED", input_credit: null }))!.change,
    ).toBeNull();
    expect(
      words(preview({ tax: "0.0000", self_assessed: "180.0000" }))!.tax,
    ).toEqual({ label: "Reverse charge", amount: "180.0000" });
    expect(words(preview({ tax: "0.0000", why: "NO_TAX" }))).toBeNull();
  });

  it("words the refusals, without a line number nobody sees", () => {
    const said = (text: string) => purchaseRefusal(new Error(text));
    expect(said("FORBIDDEN: invalid_hsn_sac:1")).toBe("Use 4, 6 or 8 digits.");
    expect(said("itc_override_under_composition:1")).toMatch(/^No GST can be/);
    expect(said("party_role_required:VENDOR")).toMatch(/not a vendor/);
    expect(said("something_else")).toBeNull();
  });
});

describe("a paid expense", () => {
  const fill = async () => {
    mountScreen(<QuickExpenseScreen />);
    fireEvent.changeText(await screen.findByLabelText("Amount"), "1180");
    fireEvent.press(screen.getByRole("button", { name: "Continue" }));
    await choose("Category", "Travel");
    await choose("Vendor", "Acme Supplies");
    await choose("GST", "GST18");
  };
  const save = () => screen.getByRole("button", { name: "Save expense" });

  it("shows what goes to cost before it can be saved, and claims once told what it was", async () => {
    answer = (body) => (body.hsn_sac === "996511" ? claimed() : preview());
    await fill();
    expect(save()).toBeDisabled();
    expect(
      await screen.findByText(/until you say what was bought/),
    ).toBeTruthy();
    expect(previews.at(-1)).toMatchObject({
      amount: "1180",
      currency: "INR",
      vendor_party_id: "v1",
      tax_code: "GST18",
    });
    expect(save()).toBeEnabled();
    // Half a code is not asked about, and what was worked out is gone.
    const asked = previews.length;
    fireEvent.changeText(screen.getByLabelText("HSN or SAC code"), "996");
    expect(save()).toBeDisabled();
    fireEvent.changeText(screen.getByLabelText("HSN or SAC code"), "996511");
    expect(await screen.findByText("Claimed as input credit.")).toBeTruthy();
    expect(previews).toHaveLength(asked + 1);
    fireEvent.press(save());
    await waitFor(() => expect(server.sent).toHaveLength(1));
    expect(server.sent[0]!.payload).toMatchObject({
      tax_code: "GST18",
      hsn_sac: "996511",
    });
    expect(server.sent[0]!.payload).not.toHaveProperty("itc_override");
  });

  it("claims for a reason, and drops it when something else was bought", async () => {
    answer = (body) =>
      body.itc_override
        ? claimed({
            why: "STATED_BY_PERSON",
            input_credit: credit({
              eligibility: "ELIGIBLE",
              overridden: true,
              override_reason: REASON,
            }),
          })
        : preview();
    await fill();
    fireEvent.press(await screen.findByText("Claim it"));
    expect(save()).toBeDisabled();
    const field = screen.getByLabelText("Why claim it");
    fireEvent.changeText(field, REASON.slice(0, 12));
    // Typing goes on while the figures are worked out again.
    expect(screen.getByLabelText("Working out the GST")).toBeTruthy();
    expect(screen.getByLabelText("Why claim it")).toBe(field);
    fireEvent.changeText(field, REASON);
    expect(
      await screen.findByText("Claimed, for the reason given."),
    ).toBeTruthy();
    fireEvent.press(save());
    await waitFor(() => expect(server.sent).toHaveLength(1));
    expect(server.sent[0]!.payload.itc_override).toEqual({
      outcome: "ELIGIBLE",
      reason: REASON,
    });
    await choose("What was bought", "Diesel van");
    expect(screen.queryByLabelText("Why claim it") === null).toBe(true);
  });

  it("asks for a vendor first, and says a refusal in words", async () => {
    answer = () =>
      new Response(
        JSON.stringify({ error: { message: "party_role_required:VENDOR" } }),
        { status: 403 },
      );
    mountScreen(<QuickExpenseScreen />);
    fireEvent.changeText(await screen.findByLabelText("Amount"), "1180");
    fireEvent.press(screen.getByRole("button", { name: "Continue" }));
    await choose("GST", "GST18");
    expect(screen.getByText("Choose a vendor")).toBeTruthy();
    expect(previews).toHaveLength(0);
    await choose("Vendor", "Acme Supplies");
    expect(
      await screen.findByText(
        /That contact is not a vendor/,
        {},
        { timeout: 4000 },
      ),
    ).toBeTruthy();
    expect(save()).toBeDisabled();
  });

  it("carries what was typed to a bill when somebody else has to approve it", async () => {
    server.answer = () =>
      receipt("DENIED", { error_reason: "bill_needs_second_person" });
    await fill();
    fireEvent.changeText(screen.getByLabelText("Memo"), "Tyres & tubes");
    await screen.findByText(/until you say what was bought/);
    fireEvent.press(save());
    fireEvent.press(await screen.findByText("Enter as a bill"));
    expect(mockPush).toHaveBeenCalledWith("/purchases/bills/new");
    expect(heldBill()).toMatchObject({ vendorId: "v1", memo: "Tyres & tubes" });
    // Not the amount: it includes the GST, and a bill's price does not.
    expect(Object.values(heldBill()!)).not.toContain("1180");
    // The form takes them once: the next bill starts empty.
    stopQueries();
    mountScreen(<BillNewScreen />);
    // The vendor is known, so the first question is what the bill says.
    fireEvent.changeText(
      await screen.findByLabelText("Vendor invoice number"),
      "V-1",
    );
    await choose("Currency", "INR");
    fireEvent.press(screen.getByRole("button", { name: "Continue" }));
    fireEvent.press(await screen.findByText("Tyres & tubes"));
    expect(await screen.findByDisplayValue("Tyres & tubes")).toBeTruthy();
    expect(heldBill()).toBeNull();
  });
});

describe("a bank line", () => {
  const line = (over = {}) => ({
    bank_line_id: "bl1",
    bank_account_id: "b1",
    bank_account_name: "Current account",
    booking_date: "2026-12-21",
    value_date: null,
    amount: "1180.0000",
    direction: "OUT",
    currency: "INR",
    description: "Van hire",
    reference: null,
    payee: null,
    row_version: 1,
    open_session_id: null,
    suggestion: null,
    recorded_entry: null,
    rule_suggestion: null,
    payment_suggestions: [],
    ...over,
  });

  it("is filed with its GST, once what becomes of it was shown", async () => {
    server.reads["banking/review_queue"] = page([line()]);
    mountScreen(<ReviewScreen />);
    fireEvent.press(await screen.findByText("Van hire"));
    fireEvent.press(await screen.findByText("More about this payment"));
    fireEvent.press(await screen.findByText("₹1,180.00"));
    await choose("Account", "Travel");
    await choose("Vendor", "Acme Supplies");
    await choose("GST", "GST18");
    await choose("What was bought", "Diesel van");
    expect(
      await screen.findByText(/this item’s code does not decide it/),
    ).toBeTruthy();
    expect(previews.at(-1)).toEqual({
      bank_line_id: "bl1",
      party_id: "v1",
      tax_code: "GST18",
      catalog_item_id: "i1",
    });
    fireEvent.press(screen.getAllByText("Categorize").at(-1)!);
    // The question and the figures, and nothing over them.
    expect(screen.getByText("Post ₹1,180.00 out to Travel?")).toBeTruthy();
    expect(screen.getByText("Added to the cost")).toBeTruthy();
    expect(screen.queryByLabelText(/^Vendor/) === null).toBe(true);
    fireEvent.press(screen.getByText("Confirm"));
    await waitFor(() => expect(server.sent).toHaveLength(1));
    expect(server.sent[0]!.payload).toMatchObject({
      bank_line_id: "bl1",
      party_id: "v1",
      tax_code: "GST18",
      catalog_item_id: "i1",
    });
  });

  it("says what a rule would do with the GST beside Accept", async () => {
    server.reads["banking/review_queue"] = page([
      line({
        rule_suggestion: {
          rule_id: "r1",
          name: "Van hire",
          row_version: 1,
          account_id: "acc-1",
        },
      }),
    ]);
    server.reads["banking/list_rules"] = page([
      {
        rule_id: "r1",
        account_name: "Travel",
        party_id: "v1",
        tax_code: "GST18",
        catalog_item_id: null,
        hsn_sac: "9966",
      },
    ]);
    mountScreen(<ReviewScreen />);
    expect(
      await screen.findByText(/^GST ₹180\.00\. .*the rule doesn’t say enough/),
    ).toBeTruthy();
    expect(previews).toEqual([
      {
        bank_line_id: "bl1",
        party_id: "v1",
        tax_code: "GST18",
        hsn_sac: "9966",
      },
    ]);
  });
});
