//! GST that will not be claimed is said before a bill is saved, with the reason
//! and a way to claim it. Reverse charge, TDS and TCS are shown where they
//! apply, as the server worked them out.

import React from "react";
import { fireEvent, screen, waitFor } from "@testing-library/react-native";
import type { DraftTaxPreview } from "@finops/api-client";

import {
  creditRefusal,
  creditView,
  draftCharges,
  issuedCharges,
  setLineCredit,
} from "../src/lib/india-tax";
import { QuickExpenseScreen } from "../src/screens/expenses/QuickExpenseScreen";
import { BillReviewScreen } from "../src/screens/money-out/BillReviewScreen";
import { handBill, heldBill } from "../src/lib/purchases";
import { saveLineTaxChoice } from "../src/screens/money/api";
import { BillNewScreen } from "../src/screens/purchases/BillNewScreen";
import { mountScreen, stopQueries } from "../test-support/mount";
import { StandIn, page, receipt } from "../test-support/stand-in";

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
jest.mock("../src/lib/ui-hooks", () => ({
  ...jest.requireActual("../src/lib/ui-hooks"),
  useActiveTenant: () => "t1",
}));
jest.mock("../src/lib/finance", () => ({
  ...jest.requireActual("../src/lib/finance"),
  usePrimaryBook: () => ({ data: "book-1", isLoading: false }),
  listBookAccounts: async () => [],
}));
const mockCountry = { value: "IN" };
jest.mock("../src/lib/preferences", () => ({
  getPreferences: async () => ({
    base_currency: "INR",
    country: mockCountry.value,
  }),
  getCapabilityScope: async () => ({
    granted_capabilities: ["bill:draft"],
    denied_operations: [],
  }),
}));

const UNREVIEWED = {
  eligibility: "UNREVIEWED",
  blocked: false,
  rule_key: null,
  reason: null,
  unevaluated: ["motor-vehicles", "health-beauty-cosmetic"],
  overridden: false,
  override_reason: null,
};
const taxLine = (line_key: string, over = {}) => ({
  line_key,
  extended: "1000.0000",
  tax: "180.0000",
  self_assessed: "0.0000",
  net: "1000.0000",
  gross: "1180.0000",
  tax_code: "GST18",
  charge_basis: "SUPPLIER",
  components: [{ name: "IGST", rate: "18", tax_amount: "180.0000" }],
  tax_source: "DETERMINED",
  candidates: [],
  other_codes: [],
  outcome: "determined",
  stale: false,
  input_credit: UNREVIEWED,
  ...over,
});
const preview = (lines: unknown[], tax = {}, over = {}) =>
  ({
    header_id: "h1",
    tax: {
      engaged: true,
      tax_date: "2026-12-20",
      tax_date_source: "draft",
      place_of_supply_override: null,
      input_credit_checked: true,
      withholding: null,
      collection: null,
      ...tax,
    },
    lines,
    self_assessed_total: "0.0000",
    ...over,
  }) as unknown as DraftTaxPreview;
const docLine = (line_id: string, ordinal: number, over = {}) => ({
  line_id,
  header_id: "h1",
  ordinal,
  description: `Thing ${ordinal}`,
  catalog_item_id: null,
  quantity: "1",
  unit_price: "1000.0000",
  discount_percent: "0",
  tax_code: "GST18",
  tax_mode: null,
  uom_code: null,
  account_id: "a1",
  dimension_set_id: null,
  source_line_ref: null,
  detail: {},
  ...over,
});
const HEADER = {
  header_id: "h1",
  kind: "BILL",
  status: "DRAFT",
  party_id: "p1",
  book_id: "book-1",
  currency: "INR",
  row_version: 4,
};
const WHY = "Used for driving lessons";
const claimed = { itc_override: { outcome: "ELIGIBLE", reason: WHY } };
/** A claimed line's credit in the preview, as the server sends it. */
const HELD = {
  input_credit: {
    ...UNREVIEWED,
    eligibility: "ELIGIBLE",
    overridden: true,
    override_reason: WHY,
  },
};

const server = new StandIn();
beforeEach(() => {
  jest.clearAllMocks();
  mockParams = {};
  mockCountry.value = "IN";
  server.sent = [];
  server.reads = {
    "commercial/get_header": HEADER,
    "commercial/list_lines": { items: [docLine("l1", 1)] },
    "commercial/preview_totals": preview([taxLine("l1")]),
    "commercial/list_contacts": page([
      { id: "c1", party_id: "p1", name: "Acme Supplies" },
    ]),
  };
  server.answer = ({ operation }) =>
    receipt("SUCCEEDED", {
      result:
        operation === "payables.bill.register"
          ? { bill: { bill_id: "b1" } }
          : { header_id: "h1" },
    });
  server.start();
});
afterEach(() => {
  stopQueries();
  server.stop();
});

const operations = () => server.sent.map((sent) => sent.operation);

describe("whether GST can be claimed, in words", () => {
  const view = (credit: object | null, over = {}) =>
    creditView(taxLine("l1", { input_credit: credit, ...over }) as never);

  it("says what was not reviewed, and why", () => {
    expect(view(UNREVIEWED)).toEqual({
      label: "Not reviewed: posted to cost",
      why: "This line has no HSN or SAC code to check.",
      unclaimed: true,
      change: "claim",
    });
  });

  it("names a blocked credit, a claim with its reason, and one that is fine", () => {
    const blocked = {
      ...UNREVIEWED,
      eligibility: "INELIGIBLE",
      blocked: true,
      reason: "motor_vehicles",
    };
    expect(view(blocked)?.label).toBe("Not creditable: 17(5) motor vehicles");
    expect(
      view({
        ...blocked,
        eligibility: "ELIGIBLE",
        overridden: true,
        override_reason: WHY,
      }),
    ).toEqual({
      label: "Claimed by you",
      why: `Reason: ${WHY}`,
      unclaimed: false,
      change: "undo",
    });
    expect(view({ ...UNREVIEWED, eligibility: "ELIGIBLE" })?.unclaimed).toBe(
      false,
    );
  });

  it("offers no claim under composition, and nothing where there is no GST", () => {
    const composition = {
      ...UNREVIEWED,
      eligibility: "INELIGIBLE",
      reason: "composition_taxpayer",
    };
    expect(view(composition)?.change).toBeNull();
    expect(view(UNREVIEWED, { tax: "0.0000" })).toBeNull();
    expect(view(null)).toBeNull();
    // Tax the business owes itself can be claimed or lost all the same.
    expect(
      view(UNREVIEWED, { tax: "0.0000", self_assessed: "180.0000" }),
    ).not.toBeNull();
  });
});

describe("a bill whose GST would become cost", () => {
  const fill = async () => {
    handBill({
      vendorId: "p1",
      date: "2026-12-20",
      accountId: "",
      memo: "Thing 1",
    });
    mountScreen(<BillNewScreen />);
    fireEvent.changeText(
      await screen.findByLabelText("Vendor invoice number"),
      "V-9",
    );
    fireEvent.changeText(screen.getByLabelText("Unit price, line 1"), "1000");
    fireEvent.press(screen.getByRole("button", { name: "Save" }));
  };

  it("is not saved before the person has seen it", async () => {
    await fill();
    expect(
      await screen.findByText("Not reviewed: posted to cost"),
    ).toBeTruthy();
    expect(
      screen.getByText("The GST of one line will not be claimed."),
    ).toBeTruthy();
    expect(operations()).toEqual(["commercial.document.draft"]);
    // The saved fields fold away, so the reason is what the person sees.
    expect(screen.queryByLabelText("Unit price, line 1") === null).toBe(true);
    expect(screen.getByText("V-9")).toBeTruthy();
    fireEvent.press(await screen.findByRole("button", { name: "Save anyway" }));
    await waitFor(() =>
      expect(mockReplace).toHaveBeenCalledWith("/money/bills/b1"),
    );
    expect(operations()).toEqual([
      "commercial.document.draft",
      "payables.bill.register",
    ]);
  });

  it("can be claimed with a reason, and then saves as usual", async () => {
    const both = [docLine("l1", 1), docLine("l2", 2, { detail: claimed })];
    server.reads["commercial/list_lines"] = { items: both };
    const settled = taxLine("l2", HELD);
    server.reads["commercial/preview_totals"] = preview([
      taxLine("l1"),
      settled,
    ]);
    await fill();
    fireEvent.press(await screen.findByLabelText("Claim the GST of line 1"));
    // Too short a reason is not sent.
    fireEvent.changeText(screen.getByLabelText("Reason"), "too short");
    fireEvent.press(screen.getByText("Claim"));
    expect(operations()).toEqual(["commercial.document.draft"]);

    fireEvent.changeText(screen.getByLabelText("Reason"), WHY);
    server.reads["commercial/preview_totals"] = preview([
      { ...settled, line_key: "l1" },
      settled,
    ]);
    fireEvent.press(screen.getByText("Claim"));
    await waitFor(() => expect(server.sent).toHaveLength(2));
    expect(server.sent[1]).toMatchObject({
      operation: "commercial.document.update",
      payload: { header_id: "h1", expected_version: 4 },
    });
    // The other line's claim is sent again: the server replaces every line.
    expect(
      (server.sent[1]!.payload.lines as unknown[]).map(
        (line) => (line as typeof claimed).itc_override,
      ),
    ).toEqual([claimed.itc_override, claimed.itc_override]);
    fireEvent.press(await screen.findByRole("button", { name: "Save" }));
    await waitFor(() =>
      expect(mockReplace).toHaveBeenCalledWith("/money/bills/b1"),
    );
  });

  it("asks nothing outside India", async () => {
    mockCountry.value = "GB";
    await fill();
    await waitFor(() =>
      expect(mockReplace).toHaveBeenCalledWith("/money/bills/b1"),
    );
  });

  it("keeps a claim when another line's tax code is chosen", async () => {
    await saveLineTaxChoice(
      "t1",
      {
        header_id: "h1",
        expected_version: 4,
        lines: [
          docLine("l1", 1, { detail: claimed }),
          docLine("l2", 2),
        ] as never,
        preview: preview([taxLine("l1", HELD), taxLine("l2")]),
        ordinal: 2,
        code: "GST5",
      },
      "book-1",
    );
    expect(server.sent[0]!.payload.lines).toMatchObject([
      claimed,
      { tax_code: "GST5" },
    ]);
  });

  it("takes a claim back, and only that one", async () => {
    await setLineCredit(
      {
        headerId: "h1",
        version: 4,
        bookId: "book-1",
        lines: [docLine("l1", 1), docLine("l2", 2)] as never,
        preview: preview([taxLine("l1", HELD), taxLine("l2", HELD)]),
        ordinal: 1,
        reason: null,
      },
      "k1",
    );
    const [first, second] = server.sent[0]!.payload.lines as object[];
    expect(first).not.toHaveProperty("itc_override");
    expect(second).toMatchObject(claimed);
  });

  it("puts a refused claim in words", () => {
    expect(
      creditRefusal(new Error("itc_override_under_composition:1")),
    ).toMatch(/composition/);
    expect(creditRefusal(new Error("something else"))).toBeNull();
  });
});

describe("a bill under review", () => {
  const bill = (lifecycle: string) => ({
    bill: {
      bill_id: "b1",
      header_id: "h1",
      party_id: "p1",
      book_id: "book-1",
      vendor_reference: "V-9",
      vendor_invoice_date: "2026-12-20",
      declared_total: "1180.0000",
      currency: "INR",
      lifecycle,
      duplicate_state: "NONE",
    },
    events: [],
  });
  beforeEach(() => {
    mockParams = { id: "b1" };
  });

  it("can still be claimed on until approval is asked", async () => {
    server.reads["payables/get_bill"] = bill("RECEIVED");
    const received = mountScreen(<BillReviewScreen />);
    expect(
      await screen.findByLabelText("Claim the GST of line 1"),
    ).toBeTruthy();
    received.unmount();
    stopQueries();

    // An approval is for the exact draft: changing it would void the approval.
    server.reads["payables/get_bill"] = bill("SUBMITTED");
    mountScreen(<BillReviewScreen />);
    expect(
      await screen.findByText("Not reviewed: posted to cost"),
    ).toBeTruthy();
    expect(screen.queryByLabelText("Claim the GST of line 1") === null).toBe(
      true,
    );
  });

  it("shows what was withheld once it is in the books", async () => {
    server.reads["payables/get_bill"] = bill("POSTED");
    server.reads["tax/document-facts"] = { facts: { reverse_charge: true } };
    server.reads["tax/document-withholding"] = {
      withholding: {
        section: "S1",
        direction: "DEDUCT",
        rate: "7.0000",
        rate_source: "NO_PAN",
        amount: "70.0000",
        below_threshold: false,
        certificate_number: null,
      },
    };
    mountScreen(<BillReviewScreen />);
    expect(await screen.findByText("TDS S1 · 7%")).toBeTruthy();
    expect(screen.getByText("₹70.00")).toBeTruthy();
    expect(screen.getByText("Reverse charge")).toBeTruthy();
  });
});

describe("reverse charge, TDS and TCS", () => {
  it("are the server's figures, with what to pay", () => {
    const amounts = {
      section: "S1",
      rate: "10.0000",
      rate_source: "DEDUCTEE_KIND",
      certificate_number: null,
      below_threshold: false,
      catch_up_suggestion: null,
      approximate: true,
      amount: "100.0000",
    };
    expect(
      draftCharges(
        preview(
          [],
          { withholding: { ...amounts, net_payable: "900.0000" } },
          { self_assessed_total: "180.0000" },
        ),
        "INR",
      ).map((c) => [c.label, c.amount]),
    ).toEqual([
      ["Reverse charge", "180.0000"],
      ["TDS S1 · 10%", "100.0000"],
      ["To pay the vendor", "900.0000"],
    ]);
    expect(
      draftCharges(
        preview([], { collection: { ...amounts, total_due: "1280.0000" } }),
        "INR",
      ),
    ).toEqual([
      { label: "TCS S1 · 10%", amount: "100.0000", note: "Rate not verified." },
      { label: "Total with TCS", amount: "1280.0000", note: null },
    ]);
  });

  it("say what is wrong with a section, and why there is no TDS", () => {
    expect(
      draftCharges(
        preview([], {
          withholding: {
            section: "S1",
            problem: "withholding_section_not_in_force:S1:2026-12-20",
          },
        }),
        "INR",
      ),
    ).toEqual([
      {
        label: "TDS S1",
        amount: null,
        note: "Section S1 does not apply on this date. Choose another.",
      },
    ]);
    expect(
      draftCharges(
        preview([], { withholding: { section: null, none_reason: "Refund" } }),
        "INR",
      ),
    ).toEqual([{ label: "No TDS", amount: null, note: "Refund" }]);
    expect(draftCharges(preview([]), "INR")).toEqual([]);
    expect(issuedCharges(null, null)).toEqual([]);
  });
});

describe("a quick expense where GST is registered", () => {
  it("says its GST is cost, and carries what was typed to a bill", async () => {
    server.reads["tax/registrations"] = {
      registrations: [
        { id: "r1", pack_id: "in-gst", jurisdiction: "IN-27", is_active: true },
      ],
    };
    mountScreen(<QuickExpenseScreen />);
    fireEvent.changeText(await screen.findByLabelText("Amount"), "1180");
    fireEvent.changeText(screen.getByLabelText("Memo"), "Tyres & tubes");
    fireEvent.press(await screen.findByText("Enter as a bill"));
    expect(mockPush).toHaveBeenCalledWith("/purchases/bills/new");
    // Not the amount: it includes the GST, and a bill's price does not.
    expect(Object.values(heldBill()!)).not.toContain("1180");
    // The form takes them once: the next bill starts empty.
    stopQueries();
    mountScreen(<BillNewScreen />);
    expect(await screen.findByDisplayValue("Tyres & tubes")).toBeTruthy();
    expect(heldBill()).toBeNull();
  });
});
