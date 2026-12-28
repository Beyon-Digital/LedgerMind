//! An expense claim's GST: the supplier's invoice it is claimed on, read off the
//! receipt and checked by the person, and what goes to cost without it.

import React from "react";
import { Keyboard } from "react-native";
import { act, fireEvent, screen, waitFor } from "@testing-library/react-native";

import { validGstin } from "../src/lib/gstin";
import {
  NOTHING_SAID,
  NO_SUPPLIER,
  boughtFields,
  boughtProblem,
  claimRefusal,
  creditOutcome,
  supplierErrors,
} from "../src/lib/purchase-facts";
import { fillSupplier, receiptFacts } from "../src/lib/receipt-facts";
import { ExpenseScreen } from "../src/screens/expenses/ExpenseScreen";
import { mountScreen, stopQueries } from "../test-support/mount";
import { StandIn, page, receipt } from "../test-support/stand-in";

const mockReplace = jest.fn();
jest.mock("expo-router", () => ({
  useRouter: () => ({
    push: jest.fn(),
    replace: mockReplace,
    canGoBack: () => true,
  }),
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
jest.mock("../src/lib/ui-hooks", () => ({
  ...jest.requireActual("../src/lib/ui-hooks"),
  useActiveTenant: () => "t1",
}));
jest.mock("../src/lib/finance", () => ({
  ...jest.requireActual("../src/lib/finance"),
  usePrimaryBook: () => ({ data: "book-1", isLoading: false }),
}));
jest.mock("../src/lib/preferences", () => ({
  getPreferences: async () => ({ country: "IN" }),
}));
jest.mock("../src/components/employee-picker", () => {
  const { Text } = jest.requireActual("react-native");
  return {
    EmployeePicker: ({ onChange }: { onChange: (id: string) => void }) => (
      <Text onPress={() => onChange("emp-1")}>Choose Asha</Text>
    ),
  };
});
const mockChoose = jest.fn();
jest.mock("../src/components/document-source", () => ({
  useDocumentSource: () => ({ choose: mockChoose, sheet: null }),
}));
const mockUpload = jest.fn();
jest.mock("../src/lib/documents", () => ({
  uploadDocument: (file: unknown) => mockUpload(file),
}));

const SUPPLIER = "29AAGCA1234F1Z0";
const OTHER = "07BBBCB5678K1Z8";
const OWN = "27AAAAA0000A1Z2";
const RECEIPT = `ACME TAXI SERVICES
GSTIN: ${SUPPLIER}
Bill to: Sample Traders ${OWN}
Tax Invoice No: AT/26-27/118   Date: 12/12/2026
Total 1,180.00`;

describe("a GSTIN", () => {
  it("is checked by its shape, its state and its check digit", () => {
    for (const good of [SUPPLIER, OTHER, OWN, "27AAPFU0939F1ZV"])
      expect(validGstin(good)).toBe(true);
    for (const bad of [
      "29AAGCA1234F1Z1", // the check digit
      "29AAGCA1234F120", // no Z
      "45AAGCA1234F1Z0", // no such state
      "29AAGCA1234F1Z",
      "",
    ])
      expect(validGstin(bad)).toBe(false);
  });
});

describe("what a receipt says", () => {
  const about = { own: [OWN], by: "2026-12-25" };
  it("is the supplier's GSTIN, number and date, not our own", () => {
    expect(receiptFacts(RECEIPT, about)).toEqual({
      gstin: SUPPLIER,
      number: "AT/26-27/118",
      date: "2026-12-12",
    });
    expect(receiptFacts("Bill No. 4471\nDt 3 Dec 2026", about)).toEqual({
      number: "4471",
      date: "2026-12-03",
    });
  });

  it("leaves out what is not plain", () => {
    // Two that could be the supplier's, two days, and headings in a row.
    expect(
      receiptFacts(
        `${SUPPLIER} ${OTHER}\n01/12/2026 to 05/12/2026\nInvoice No. Date`,
        about,
      ),
    ).toEqual({});
    // A misread character, a day not reached yet, and one that is not a day.
    expect(
      receiptFacts("29AAGCA1234F1Z1 31/12/2026 45/45/2026", about),
    ).toEqual({});
    expect(receiptFacts("", about)).toEqual({});
  });

  it("fills only what nobody typed, and gives way to a new receipt", () => {
    const first = { gstin: SUPPLIER, number: "A-1", date: "2026-12-12" };
    expect(fillSupplier({ ...NO_SUPPLIER, number: "MINE" }, first)).toEqual({
      ...first,
      number: "MINE",
    });
    expect(
      fillSupplier({ ...first, number: "MINE" }, { gstin: OTHER }, first),
    ).toEqual({ gstin: OTHER, number: "MINE", date: "" });
  });
});

describe("the supplier's invoice of a line", () => {
  const by = "2026-12-25";
  const whole = {
    gstin: ` ${SUPPLIER.toLowerCase()}`,
    number: "A-1 ",
    date: by,
  };
  const said = (supplier = NO_SUPPLIER) => ({
    ...NOTHING_SAID,
    taxCode: "GST18",
    supplier,
  });
  it("is needed whole or not at all, and not after the claim", () => {
    expect(supplierErrors(NO_SUPPLIER, by)).toEqual({});
    expect(supplierErrors(whole, by)).toEqual({});
    expect(
      Object.keys(supplierErrors({ ...NO_SUPPLIER, number: "A-1" }, by)),
    ).toEqual(["gstin", "date"]);
    expect(supplierErrors({ ...whole, date: "2026-12-26" }, by).date).toMatch(
      /after the claim/,
    );
    expect(boughtProblem(said({ ...whole, number: "" }), "emp-1", by)).toBe(
      "supplier",
    );
    expect(boughtProblem(said(), "emp-1", by)).toBeNull();
  });

  it("is sent tidy, and left out when there is none", () => {
    expect(boughtFields(said(whole)).supplier_invoice).toEqual({
      gstin: SUPPLIER,
      number: "A-1",
      date: by,
    });
    expect(boughtFields(said())).toEqual({ tax_code: "GST18" });
    expect(boughtFields({ ...said(whole), taxCode: "" })).toEqual({});
  });

  it("has to be there before a person can claim against the rules", () => {
    const blocked = {
      tax: "180.0000",
      self_assessed: "0.0000",
      claimed: "0.0000",
      to_cost: "180.0000",
      cost: "1180.0000",
      why: "RULE",
      input_credit: { eligibility: "INELIGIBLE", reason: "motor_vehicles" },
    } as never;
    expect(creditOutcome(blocked, said(), "GST")!.change).toBeNull();
    expect(creditOutcome(blocked, said(whole), "GST")!.change).toBe("claim");
  });

  it("is refused in words that name the line", () => {
    expect(claimRefusal(new Error("supplier_gstin_is_your_own:2"))).toBe(
      "Line 2: That GSTIN is your own. Enter the supplier’s.",
    );
    expect(claimRefusal(new Error("capability:bill:draft"))).toBeNull();
  });
});

describe("a claim", () => {
  const server = new StandIn();
  const previews: Record<string, unknown>[] = [];
  const asked: string[] = [];
  let text: unknown = RECEIPT;
  const credit = (eligibility: string) => ({
    eligibility,
    blocked: false,
    rule_key: null,
    reason: null,
    unevaluated: [],
    overridden: false,
    override_reason: null,
  });

  beforeEach(() => {
    jest.clearAllMocks();
    jest.useFakeTimers({
      now: new Date("2026-12-25T10:00:00Z"),
      doNotFake: [
        "setTimeout",
        "clearTimeout",
        "setInterval",
        "clearInterval",
        "setImmediate",
        "clearImmediate",
        "queueMicrotask",
        "nextTick",
        "requestAnimationFrame",
        "cancelAnimationFrame",
        "performance",
      ],
    });
    previews.length = 0;
    asked.length = 0;
    text = RECEIPT;
    server.sent = [];
    server.answer = ({ operation }) =>
      receipt("SUCCEEDED", {
        result:
          operation === "expenses.claim.register"
            ? { claim: { claim_id: "c1" } }
            : {},
      });
    server.reads = {
      "context/get_entity_profile": {
        functional_currency: "INR",
        display_name: "Sample Traders",
      },
      "expenses/active_profile": { name: "DEFAULT" },
      "tax/registrations": {
        registrations: [
          {
            id: "r1",
            pack_id: "in-gst",
            is_active: true,
            registration_number: OWN,
          },
        ],
      },
      "tax/profile": {
        profile: {
          codes: [{ code: "GST18", name: "GST 18%", is_active: true }],
        },
      },
      "commercial/list_catalog_items": page([]),
      "/extract": () =>
        text instanceof Response ? text : { extraction: { text } },
      "expenses/preview_claim_line": (body: Record<string, unknown>) => {
        previews.push(body);
        const proven = !!body.supplier_invoice;
        return {
          makes: "BILL",
          currency: "INR",
          amount: "1180.0000",
          net: "1000.0000",
          tax_code: "GST18",
          tax: "180.0000",
          self_assessed: "0.0000",
          components: [],
          claimed: proven ? "180.0000" : "0.0000",
          to_cost: proven ? "0.0000" : "180.0000",
          cost: proven ? "1000.0000" : "1180.0000",
          why: proven ? "NO_RULE_BLOCKS" : "NO_SUPPLIER_INVOICE",
          input_credit: credit(proven ? "ELIGIBLE" : "INELIGIBLE"),
        };
      },
    };
    mockChoose.mockResolvedValue({ uri: "file:///r.jpg", name: "taxi.jpg" });
    mockUpload.mockResolvedValue({ id: "m1", checksum_sha256: "abc" });
    server.start(asked);
  });
  afterEach(() => {
    stopQueries();
    server.stop();
    jest.useRealTimers();
  });

  const next = () => screen.getByRole("button", { name: "Continue" });
  const onTo = async (question: string) => {
    fireEvent.press(next());
    await screen.findByText(question);
  };
  /** From the list of lines to the end, and sends it. */
  const submit = async () => {
    fireEvent.press(screen.getByText("Done"));
    await onTo("When is it handed in?");
    await onTo("Is this right?");
    const button = screen.getByRole("button", { name: "Submit expense" });
    expect(button).toBeEnabled();
    fireEvent.press(button);
  };
  const fill = async () => {
    mountScreen(<ExpenseScreen />);
    fireEvent.press(await screen.findByText("Choose Asha"));
    await onTo("What was spent?");
    fireEvent.press(screen.getByText("Add an expense"));
    fireEvent.changeText(
      screen.getByLabelText("Description, Line 1"),
      "Taxi to client",
    );
    expect(await screen.findByText("Amount, tax included (INR)")).toBeTruthy();
    fireEvent.changeText(
      screen.getByLabelText("Amount, tax included, Line 1"),
      "1180",
    );
  };
  const tax = async () => {
    fireEvent.press(await screen.findByLabelText(/^GST/));
    fireEvent.press(await screen.findByText("GST18"));
  };
  const addReceipt = async () => {
    await act(async () => {
      fireEvent.press(screen.getByText(/Add the receipt|^Receipt:/));
    });
    await screen.findByText("Receipt: taxi.jpg");
  };

  it("goes to cost without the supplier's invoice, and is claimed once the receipt says it", async () => {
    await fill();
    await tax();
    // The way to Submit is shut until what becomes of the GST was shown.
    expect(next()).toBeDisabled();
    expect(
      await screen.findByText(/enter the supplier's GSTIN, invoice number/),
    ).toBeTruthy();
    // It may still be sent: the tax is then part of the cost.
    await waitFor(() => expect(next()).toBeEnabled());
    expect(screen.queryByText("Claim it") === null).toBe(true);
    expect(previews[0]).toMatchObject({
      party_id: "emp-1",
      report_date: "2026-12-25",
      amount: "1180",
      tax_code: "GST18",
    });
    expect(previews[0]).not.toHaveProperty("supplier_invoice");

    await addReceipt();
    expect(await screen.findByDisplayValue(SUPPLIER)).toBeTruthy();
    expect(screen.getByDisplayValue("AT/26-27/118")).toBeTruthy();
    expect(screen.getAllByText("From the receipt. Check it.")).toHaveLength(3);
    expect(await screen.findByText("Claimed as input credit.")).toBeTruthy();

    // The person corrects it: theirs is sent, and no longer said to be read.
    fireEvent.changeText(
      screen.getByLabelText("Supplier’s invoice number"),
      "AT/26-27/119",
    );
    expect(screen.getAllByText("From the receipt. Check it.")).toHaveLength(2);
    await waitFor(() => expect(next()).toBeEnabled());
    await submit();
    await waitFor(() =>
      expect(mockReplace).toHaveBeenCalledWith("/tools/expense/c1/submitted"),
    );
    const claim = server.sent[0]!.payload as {
      lines: unknown[];
      receipts: unknown[];
    };
    expect(claim.lines[0]).toMatchObject({
      amount: "1180",
      tax_code: "GST18",
      supplier_invoice: {
        gstin: SUPPLIER,
        number: "AT/26-27/119",
        date: "2026-12-12",
      },
    });
    expect(claim.receipts).toEqual([
      expect.objectContaining({
        line_ordinal: 1,
        media_object_id: "m1",
        receipt_number: "AT/26-27/119",
        issued_date: "2026-12-12",
      }),
    ]);
    // Read and sent from one upload.
    expect(mockUpload).toHaveBeenCalledTimes(1);
  });

  it("puts the keyboard away when a list opens over it", async () => {
    const away = jest.spyOn(Keyboard, "dismiss");
    await fill();
    fireEvent.press(await screen.findByLabelText(/^GST/));
    expect(away).toHaveBeenCalled();
    away.mockRestore();
  });

  it("asks for the rest once part of it is given", async () => {
    await fill();
    await tax();
    await screen.findByText(/enter the supplier's GSTIN, invoice number/);
    fireEvent.changeText(screen.getByLabelText("Supplier’s GSTIN"), "29AAG");
    expect(screen.getByText("Check the GSTIN.")).toBeTruthy();
    expect(screen.getByText("Enter the invoice number.")).toBeTruthy();
    expect(next()).toBeDisabled();
    fireEvent.changeText(screen.getByLabelText("Supplier’s GSTIN"), "");
    await waitFor(() => expect(next()).toBeEnabled());
  });

  it("keeps the receipt when nothing can be read off it", async () => {
    text = new Response("{}", { status: 503 });
    await fill();
    await addReceipt();
    await waitFor(() => expect(next()).toBeEnabled());
    await submit();
    await waitFor(() => expect(mockReplace).toHaveBeenCalled());
    const claim = server.sent[0]!.payload as {
      lines: Record<string, unknown>[];
      receipts: unknown[];
    };
    // No tax was stated, so nothing is said about a supplier.
    expect(claim.lines[0]).not.toHaveProperty("supplier_invoice");
    expect(claim.lines[0]!.tax_code).toBeNull();
    expect(claim.receipts).toHaveLength(1);
  });

  it("says which line was refused", async () => {
    server.answer = () =>
      receipt("DENIED", { error_reason: "supplier_gstin_invalid:1" });
    await fill();
    await submit();
    expect(
      await screen.findByText("Line 1: Check the supplier’s GSTIN."),
    ).toBeTruthy();
    expect(mockReplace).not.toHaveBeenCalled();
    // It goes back to the lines, with everything still in them.
    expect(screen.getByText("What was spent?")).toBeTruthy();
    fireEvent.press(screen.getByText("Taxi to client"));
    expect(
      screen.getByLabelText("Amount, tax included, Line 1").props.value,
    ).toBe("1180");
  });

  it("asks who, what and when, shows it all, and keeps it on the way back", async () => {
    mountScreen(<ExpenseScreen />);
    await screen.findByText("Who is claiming?");
    expect(next()).toBeDisabled();
    fireEvent.press(screen.getByText("Choose Asha"));
    fireEvent.changeText(screen.getByLabelText("Memo"), "Pune visit");
    await onTo("What was spent?");
    expect(next()).toBeDisabled();
    // A line opened and put away with nothing said is not a line.
    fireEvent.press(screen.getByText("Add an expense"));
    fireEvent.press(await screen.findByText("Done"));
    expect(screen.queryByText(/^Line 1/)).toBeNull();
    fireEvent.press(screen.getByText("Add an expense"));
    fireEvent.changeText(
      await screen.findByLabelText("Description, Line 1"),
      "Taxi",
    );
    fireEvent.press(screen.getByText("Done"));
    expect(await screen.findByText(/Still needed: amount/)).toBeTruthy();
    expect(next()).toBeDisabled();
    fireEvent.press(screen.getByText("Taxi"));
    fireEvent.changeText(
      screen.getByLabelText("Amount, tax included, Line 1"),
      "250",
    );
    fireEvent.press(screen.getByText("Done"));
    await onTo("When is it handed in?");
    fireEvent.changeText(screen.getByLabelText("Claim reference"), "EXP-9");
    fireEvent.press(screen.getByText("Skip"));
    await screen.findByText("Is this right?");
    expect(screen.getByText("EXP-9")).toBeTruthy();
    expect(screen.getByText("1. Taxi")).toBeTruthy();
    expect(screen.getByText("₹250.00")).toBeTruthy();
    fireEvent.press(screen.getByLabelText("Back"));
    expect(screen.getByLabelText("Claim reference").props.value).toBe("EXP-9");
    fireEvent.press(screen.getByLabelText("Back"));
    expect(screen.getByText("Taxi")).toBeTruthy();
    fireEvent.press(screen.getByLabelText("Back"));
    expect(screen.getByLabelText("Memo").props.value).toBe("Pune visit");
    expect(server.sent).toHaveLength(0);
  });

  it("sends a claim again under the same key when its answer was lost", async () => {
    server.answer = () => new TypeError("Network request failed");
    await fill();
    await submit();
    const again = () => screen.getByRole("button", { name: "Submit expense" });
    await waitFor(() => expect(server.sent.length).toBeGreaterThan(0));
    await waitFor(() => expect(again()).toBeEnabled());
    const { key } = server.sent[0]!;
    server.sent = [];
    fireEvent.press(again());
    await waitFor(() => expect(server.sent.length).toBeGreaterThan(0));
    expect(server.sent[0]!.key).toBe(key);
  });
});
