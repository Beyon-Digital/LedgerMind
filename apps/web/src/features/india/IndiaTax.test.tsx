import { cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { resetClientEnvironment } from "@finops/api-client";

import { clearWorkspace } from "../../lib/active-workspace";
import * as files from "../../lib/save-file";
import { PartyWithholding, financialYear } from "../contacts/PartyWithholding";
import type { DocumentRow } from "../lists/api";
import {
  TENANT,
  data,
  done,
  json,
  mount,
  page,
  receipt,
  serve,
  type Call,
} from "../lists/testTransport";
import { AdvancePage } from "../paying/AdvancePage";
import { ReceiptPage } from "../money-in/ReceiptPage";
import { gstRegistration } from "../suite/lineTaxFixtures";
import { IndiaSetup, quarterLabel, recentQuarters } from "../tax/IndiaSetup";
import { PortalFiles, usePortalFileActions } from "./PortalFiles";
import { EMPTY_TRANSPORT, transportInput, transportProblem } from "./TransportFields";

let saved: { name: string; content: Blob }[];
beforeEach(() => {
  saved = [];
  vi.spyOn(files, "saveFile").mockImplementation((name, content) => {
    saved.push({ name, content });
  });
});
afterEach(() => {
  cleanup();
  clearWorkspace();
  resetClientEnvironment();
  vi.restoreAllMocks();
});

/** jsdom's Blob has no `text()`. */
const textOf = (blob: Blob) =>
  new Promise<string>((resolve) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result));
    reader.readAsText(blob);
  });

const section = {
  section: "194C",
  name: "Contractors",
  direction: "DEDUCT",
  events: ["BILL", "VENDOR_PAYMENT", "CUSTOMER_RECEIPT"],
  rates: [
    { deductee_kind: "INDIVIDUAL_HUF", rate: "1.0000" },
    { deductee_kind: "OTHER", rate: "2.0000" },
  ],
  no_pan_rate: "20.0000",
  threshold_single: "30000.0000",
  threshold_aggregate: "100000.0000",
  base: "TAXABLE_VALUE",
  source_ref: "x",
};

function world(
  handler: (call: Call) => Response | undefined = () => undefined,
  { india = true, tds = true } = {},
) {
  return serve((call) => {
    const own = handler(call);
    if (own) return own;
    if (call.url.pathname === "/api/v1/preferences")
      return json({ base_currency: "INR", country: india ? "IN" : "AE" });
    if (call.name === "tax/registrations")
      return data({
        registrations: [
          gstRegistration(),
          ...(tds ? [gstRegistration({ id: "tan", pack_id: "in-tds" })] : []),
        ],
        can_configure: true,
      });
    if (call.name === "tax/withholding-sections")
      return data({
        enabled: true,
        registration_id: "tan",
        pack_version: "1",
        approximate: true,
        date: "2026-12-25",
        sections: [section],
      });
    if (call.name === "commercial/search_parties")
      return page([{ party_id: "v-1", display_name: "Ravi Builders", email: null }]);
    return undefined;
  });
}

describe("files for the portals", () => {
  // A number a float cannot hold: reading the text as JSON would change it.
  const PAYLOAD = '{"TotInvVal":1180.10,"Big":12345678901234567.89}';

  it("saves an e-invoice exactly as the server wrote it, and never says filed", async () => {
    world((call) =>
      call.name === "tax/einvoice"
        ? data({
            header_id: "h-1",
            schema_version: "1.1",
            payload: PAYLOAD,
            digest: "d",
            issues: [],
          })
        : undefined,
    );
    const user = userEvent.setup();
    mount(<PortalFiles headerId="h-1" kind="INVOICE" number="INV/2026-1" />);
    await user.click(await screen.findByRole("button", { name: "E-invoice file" }));
    expect(await screen.findByText(/saved to check. It is not filed./)).toBeVisible();
    expect(saved[0]!.name).toBe("e-invoice-to-check-INV-2026-1.json");
    expect(await textOf(saved[0]!.content)).toBe(PAYLOAD);
  });

  it("lists what a document lacks and saves nothing", async () => {
    world((call) =>
      call.name === "tax/einvoice"
        ? data({
            header_id: "h-1",
            number: "INV-1",
            schema_version: "1.1",
            payload: null,
            issues: [{ code: "hsn", line: 1, message: "Line 1 has no HSN code." }],
          })
        : undefined,
    );
    const user = userEvent.setup();
    mount(<PortalFiles headerId="h-1" kind="INVOICE" number="INV-1" />);
    await user.click(await screen.findByRole("button", { name: "E-invoice file" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Line 1 has no HSN code.");
    expect(saved).toHaveLength(0);
  });

  it("asks how the goods travel before it makes an e-way bill file", async () => {
    const server = world((call) =>
      call.name === "tax/ewaybill"
        ? data({
            schema_version: "1",
            consignments: [{ number: "INV-1", value: "1180.0000", below_threshold: true }],
            payload: "{}",
            digest: "d",
            refused: [],
          })
        : undefined,
    );
    const user = userEvent.setup();
    mount(<PortalFiles headerId="h-1" kind="INVOICE" number="INV-1" />);
    await user.click(await screen.findByRole("button", { name: "E-way bill file" }));
    const dialog = await screen.findByRole("dialog", { name: "E-way bill file" });
    await user.type(within(dialog).getByLabelText(/Distance/), "120");
    await user.click(within(dialog).getByRole("button", { name: "Save file to check" }));
    expect(within(dialog).getByRole("alert")).toHaveTextContent(
      "Enter the vehicle number or the transporter’s GSTIN.",
    );
    expect(server.reads("tax/ewaybill")).toHaveLength(0);
    await user.type(within(dialog).getByLabelText("Vehicle number"), "mh 12 ab 1234");
    await user.click(within(dialog).getByRole("button", { name: "Save file to check" }));
    expect(await within(dialog).findByText(/It is not filed/)).toBeVisible();
    expect(server.reads("tax/ewaybill")[0]!.body).toEqual({
      header_ids: ["h-1"],
      transport: {
        mode: "ROAD",
        distance_km: 120,
        vehicle_no: "MH12AB1234",
        vehicle_type: "REGULAR",
      },
    });
    expect(saved.map((f) => f.name)).toEqual(["e-way-bill-to-check-INV-1.json"]);
  });

  it("asks for what each way of travel needs", () => {
    const by = (patch: Partial<typeof EMPTY_TRANSPORT>) =>
      transportProblem({ ...EMPTY_TRANSPORT, distance: "10", ...patch });
    expect(by({ mode: "RAIL" })).toMatch(/document’s number and date/);
    expect(by({ mode: "RAIL", docNo: "RR-1", docDate: "2026-12-01" })).toBeNull();
    expect(by({ mode: "SHIP", vehicle: "SHIP1234" })).toBeNull();
    expect(by({ transporterId: "27AAACM5586C1Z6" })).toBeNull();
    expect(by({ distance: "4001", vehicle: "MH12AB1234" })).toMatch(/4,000/);
    expect(transportInput({ ...EMPTY_TRANSPORT, distance: "10" })).not.toHaveProperty("vehicle_no");
  });

  it("gives a list one file of what can be exported and a reason for the rest", async () => {
    world((call) =>
      call.name === "tax/einvoice-batch"
        ? data({
            schema_version: "1.1",
            payload: "[]",
            digest: "d",
            documents: [
              { header_id: "a", schema_version: "1.1", payload: "{}", digest: "d", issues: [] },
              {
                header_id: "b",
                number: "INV-2",
                schema_version: "1.1",
                payload: null,
                issues: [{ code: "pin", message: "The buyer has no PIN code." }],
              },
            ],
          })
        : undefined,
    );
    let actions: ReturnType<typeof usePortalFileActions> = [];
    const Probe = () => {
      actions = usePortalFileActions();
      return <p>{actions.length} actions</p>;
    };
    mount(<Probe />);
    await screen.findByText("2 actions");
    const rows = ["a", "b"].map((header_id) => ({
      header_id,
      document_kind: "INVOICE",
      status: "ISSUED",
    })) as DocumentRow[];
    expect(actions[0]!.applies({ ...rows[0]!, status: "DRAFT" })).toBe(false);
    expect(await actions[0]!.runBatch!(rows, { attempt: "1", reason: "" })).toEqual([
      { id: "a", error: null },
      { id: "b", error: "The buyer has no PIN code." },
    ]);
    expect(saved).toHaveLength(1);
  });

  it("shows nothing outside India", async () => {
    const server = world(undefined, { india: false });
    mount(<PortalFiles headerId="h-1" kind="INVOICE" number="INV-1" />);
    await waitFor(() =>
      expect(server.calls.some((c) => c.url.pathname === "/api/v1/preferences")).toBe(true),
    );
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(document.body.textContent).toBe("");
  });
});

describe("India's tax setup", () => {
  const scheme = (over: Record<string, unknown> = {}) => ({
    registration_id: "reg-1",
    as_of: "2026-12-25",
    scheme: "REGULAR",
    composition_category: null,
    events: [],
    ...over,
  });
  const base = (call: Call) => {
    if (call.name === "tax/registration-scheme") return data(scheme());
    if (call.name === "tax/registration-details")
      return data({ details: null, can_configure: true });
    if (call.name === "tax/units")
      return data({
        units: [{ uom_code: "EA", label: "Each", gst_uqc: null, row_version: 2 }],
        codes: [
          { code: "NOS", name: "Numbers" },
          { code: "KGS", name: "Kilograms" },
        ],
      });
    return undefined;
  };
  const show = () => mount(<IndiaSetup tenant={TENANT} canConfigure />);

  it("changes the scheme, and says in words why it cannot", async () => {
    const server = world((call) =>
      call.name === "tax.registration.set_scheme"
        ? receipt("DENIED", { error_reason: "scheme_backdated" })
        : base(call),
    );
    const user = userEvent.setup();
    show();
    await user.click(await screen.findByRole("button", { name: "GST scheme" }));
    await user.click(await screen.findByRole("button", { name: "Change scheme" }));
    const dialog = await screen.findByRole("dialog", { name: "Change GST scheme" });
    await user.click(within(dialog).getByRole("button", { name: "Save" }));
    expect(within(dialog).getByText("Choose the kind of business.")).toBeVisible();
    await user.click(within(dialog).getByRole("combobox", { name: /Kind of business/ }));
    await user.click(await screen.findByRole("option", { name: "Trader" }));
    fireEvent.change(within(dialog).getByLabelText(/From/), { target: { value: "2026-04-01" } });
    await user.click(within(dialog).getByRole("button", { name: "Save" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent(
      "Documents were issued on or after that date. Choose a later one.",
    );
    expect(server.commands("tax.registration.set_scheme")[0]!.body!.payload).toEqual({
      registration_id: "reg-1",
      scheme: "COMPOSITION",
      composition_category: "TRADER",
      effective_from: "2026-04-01",
    });
  });

  it("works out what composition owes for a quarter", async () => {
    world((call) => {
      if (call.name === "tax/registration-scheme")
        return data(
          scheme({
            scheme: "COMPOSITION",
            composition_category: "TRADER",
            events: [
              {
                seq: 1,
                scheme: "COMPOSITION",
                composition_category: "TRADER",
                effective_from: "2026-04-01",
                recorded_by_kind: "USER",
                recorded_by_id: "u",
                created_at: "2026-04-01",
              },
            ],
          }),
        );
      if (call.name === "tax/composition-liability")
        return data({
          registration_id: "reg-1",
          quarter: call.url.searchParams.get("quarter"),
          from: "",
          to: "",
          documents: 3,
          foreign_currency_documents: 1,
          approximate: true,
          categories: [
            {
              category: "TRADER",
              rate: "1.0000",
              turnover: "50000.0000",
              tax: "500.0000",
              cgst: "250.0000",
              sgst: "250.0000",
            },
          ],
          total_tax: "500.0000",
        });
      return base(call);
    });
    const user = userEvent.setup();
    show();
    await user.click(await screen.findByRole("button", { name: "GST scheme" }));
    expect(await screen.findByText("Trader · 1% of ₹50,000.00")).toBeVisible();
    expect(screen.getByText("Tax to pay").nextSibling).toHaveTextContent("₹500.00");
    expect(screen.getByText("1 foreign currency document not counted")).toBeVisible();
    expect(screen.getByText("Rate not checked against current law")).toBeVisible();
  });

  it("names the quarters in words, newest first", () => {
    expect(recentQuarters("2027-02-01", 3)).toEqual(["2027-Q1", "2026-Q4", "2026-Q3"]);
    expect(quarterLabel("2026-Q4")).toBe("Oct to Dec 2026");
    expect(financialYear("2027-03-31")).toBe("2026-27");
    expect(financialYear("2099-04-01")).toBe("2099-00");
  });

  it("saves the business details with the GSTIN's own state", async () => {
    const server = world((call) =>
      call.name === "tax.registration.save_details"
        ? done({ registration_id: "reg-1", revision: 1 })
        : base(call),
    );
    const user = userEvent.setup();
    show();
    await user.click(
      await screen.findByRole("button", { name: "Business details for e-invoices" }),
    );
    await user.click(await screen.findByRole("button", { name: "Add details" }));
    const dialog = await screen.findByRole("dialog", { name: "Business details" });
    expect(within(dialog).getByText("State: Maharashtra, from the GSTIN")).toBeVisible();
    await user.type(within(dialog).getByLabelText(/Legal name/), "Acme Traders");
    await user.type(within(dialog).getByLabelText(/^Address \(required\)|^Address$/), "1 MG Road");
    await user.type(within(dialog).getByLabelText(/City or town/), "Pune");
    await user.type(within(dialog).getByLabelText(/PIN code/), "041100");
    await user.click(within(dialog).getByRole("button", { name: "Save" }));
    expect(within(dialog).getByText("Enter the six-digit PIN code.")).toBeVisible();
    await user.clear(within(dialog).getByLabelText(/PIN code/));
    await user.type(within(dialog).getByLabelText(/PIN code/), "411001");
    await user.click(within(dialog).getByRole("switch"));
    await user.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(server.commands("tax.registration.save_details")[0]!.body!.payload).toMatchObject({
      expected_revision: 0,
      state_code: "27",
      pincode: "411001",
      trade_name: null,
      einvoice_applicable: true,
    });
  });

  it("gives a unit its GST code", async () => {
    const server = world((call) =>
      call.name === "commercial.uom.set_gst_uqc" ? done({ uom_code: "EA" }) : base(call),
    );
    const user = userEvent.setup();
    show();
    await user.click(await screen.findByRole("button", { name: "GST units" }));
    expect(screen.getByText("1 without a GST code")).toBeVisible();
    await user.click(await screen.findByRole("combobox", { name: "GST code for EA" }));
    await user.click(await screen.findByRole("option", { name: "NOS · Numbers" }));
    await waitFor(() =>
      expect(server.commands("commercial.uom.set_gst_uqc")[0]!.body!.payload).toEqual({
        uom_code: "EA",
        expected_version: 2,
        gst_uqc: "NOS",
      }),
    );
  });
});

describe("tax withheld outside bills", () => {
  it("records a vendor advance under a section and says what was withheld", async () => {
    const server = world((call) => {
      if (call.name === "banking/list_accounts") return data({ items: [] });
      if (call.name === "treasury/list_cash_accounts")
        return data({
          cash_accounts: [
            { cash_account_id: "c-1", account_id: "a-1", cash_key: "Current", currency: "INR" },
          ],
        });
      if (call.name === "tax/withholding-party")
        return data({ party_id: "v-1", default_section: "194C", certificates: [], revision: 1 });
      if (call.name === "payments/preview_vendor_advance")
        return data({
          section: "194C",
          currency: "INR",
          accounting_date: "2026-12-25",
          cash: "10000.0000",
          rate: "2.0000",
          rate_source: "NO_PAN",
          certificate_number: null,
          deductee_kind: "OTHER",
          has_pan: false,
          amount: "204.0000",
          advance: "10204.0000",
          below_threshold: false,
          approximate: true,
        });
      if (call.name === "payments.payment.record")
        return done({
          payment_id: "p-1",
          withholding: { section: "194C", amount: "204.0000", base: "10204.0000" },
        });
      return undefined;
    });
    const user = userEvent.setup();
    mount(<AdvancePage />);
    await user.click(await screen.findByRole("combobox", { name: /^Vendor/ }));
    await user.click(await screen.findByRole("option", { name: /Ravi Builders/ }));
    await user.type(screen.getByLabelText(/Amount paid/), "10000");
    await user.type(screen.getByLabelText(/Bank reference/), "UTR-9");
    await waitFor(() =>
      expect(screen.getByRole("combobox", { name: /Tax withheld under/ })).toHaveTextContent(
        "194C · Contractors",
      ),
    );
    // What is withheld is said before anything is recorded.
    expect(await screen.findByText("Tax withheld at 2%")).toBeVisible();
    expect(screen.getByText("₹10,204.00")).toBeVisible();
    expect(screen.getByText("Higher rate: no PAN")).toBeVisible();
    expect(server.commands()).toHaveLength(0);
    await user.click(screen.getByRole("button", { name: "Record advance" }));
    expect(await screen.findByText("Advance recorded")).toBeVisible();
    expect(screen.getByText(/₹204.00 withheld under section 194C/)).toBeVisible();
    expect(server.commands("payments.payment.record")[0]!.body!.payload).toMatchObject({
      amount: "10000",
      party_id: "v-1",
      funding_account_id: "a-1",
      source_ref: "UTR-9",
      targets: [],
      withholding: { section: "194C" },
    });
  });

  it("offers no advance form while no section is set up", async () => {
    world(undefined, { tds: false });
    mount(<AdvancePage />);
    expect(await screen.findByText("No withholding sections are set up.")).toBeVisible();
  });

  it("takes what a customer kept back off the cash received", async () => {
    const item = {
      open_item_id: "oi-1",
      party_id: "c-1",
      book_id: "book-1",
      document_number: "INV-1",
      origin_header_id: "h-1",
      original_amount: "1180.0000",
      allocated_total: "0.0000",
      open_amount: "1180.0000",
      currency: "INR",
      due_date: "2026-12-31",
      lifecycle: "OPEN",
    };
    const server = world((call) => {
      if (call.name === "receivables/list_open_items") return page([item]);
      if (call.name === "receivables/get_open_item") return data({ item, allocations: [] });
      if (call.name === "commercial/list_contacts")
        return page([{ party_id: "c-1", name: "Meera Stores", kind: "CUSTOMER" }]);
      if (call.name === "ledger/list_accounts" || call.name.includes("accounts"))
        return page([
          {
            id: "a-1",
            account_number: "1000",
            account_name: "Bank",
            account_type: "ASSET",
            is_active: true,
            balance: "0.0000",
          },
        ]);
      if (call.name === "payments.receipt.record") return done({ settlement_id: "s-1" });
      return undefined;
    });
    const user = userEvent.setup();
    mount(<ReceiptPage tenant={TENANT} />);
    await user.click(await screen.findByRole("combobox", { name: /Invoice/ }));
    await user.click(await screen.findByRole("option", { name: /INV-1/ }));
    expect(screen.getByLabelText(/Amount received/)).toHaveValue("1180.0000");
    await user.click(await screen.findByRole("combobox", { name: "Tax deducted by the customer" }));
    await user.click(await screen.findByRole("option", { name: "194C · Contractors" }));
    await user.type(screen.getByLabelText(/Amount deducted/), "23.60");
    expect(screen.getByLabelText(/Amount received/)).toHaveValue("1156.4000");
    await user.type(screen.getByLabelText(/^Reference/), "UTR-7");
    await user.click(screen.getByRole("combobox", { name: /Received into/ }));
    await user.click(await screen.findByRole("option", { name: /1000 Bank/ }));
    await user.click(screen.getByRole("button", { name: "Receive payment" }));
    await waitFor(() => expect(server.commands("payments.receipt.record")).toHaveLength(1));
    expect(server.commands("payments.receipt.record")[0]!.body!.payload).toMatchObject({
      amount: "1156.4000",
      targets: [{ open_item_id: "oi-1", amount: "1156.4000" }],
      withholding: { section: "194C", withheld_amount: "23.60" },
    });
  });

  it("keeps a party's usual section and certificates", async () => {
    const server = world((call) => {
      if (call.name === "tax/withholding-party")
        return data({
          party_id: "v-1",
          revision: 4,
          has_pan: false,
          deductee_kind: "OTHER",
          deductee_kind_source: "pan",
          deductee_kind_override: null,
          default_section: "194C",
          certificates: [],
        });
      if (call.name === "tax/withholding-ytd")
        return data({ base: "90000.0000", withheld: "1800.0000", not_assessed: [] });
      if (call.name === "tax.withholding.party_profile.save")
        return done({ party_id: "v-1", revision: 5 });
      return undefined;
    });
    const user = userEvent.setup();
    mount(<PartyWithholding partyId="v-1" />);
    expect(await screen.findByText("Missing: the higher rate applies")).toBeVisible();
    expect(await screen.findByText("₹1,800.00")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Edit tax withholding" }));
    const dialog = await screen.findByRole("dialog", { name: "Tax withholding" });
    await user.click(within(dialog).getByRole("button", { name: "Add certificate" }));
    await user.click(within(dialog).getByRole("button", { name: "Save" }));
    expect(within(dialog).getByText("Enter the certificate number.")).toBeVisible();
    await user.type(within(dialog).getByLabelText(/^Number/), "LDC-1");
    await user.type(within(dialog).getByLabelText(/Rate/), "0.5");
    await user.type(within(dialog).getByLabelText(/Up to/), "500000");
    fireEvent.change(within(dialog).getByLabelText(/^From/), { target: { value: "2026-04-01" } });
    fireEvent.change(within(dialog).getByLabelText(/^To/), { target: { value: "2027-03-31" } });
    await user.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(server.commands()[0]!.body!.payload).toEqual({
      party_id: "v-1",
      expected_revision: 4,
      deductee_kind_override: null,
      default_section: "194C",
      certificates: [
        {
          number: "LDC-1",
          section: "194C",
          rate: "0.5",
          valid_from: "2026-04-01",
          valid_to: "2027-03-31",
          amount_limit: "500000",
        },
      ],
    });
  });
});
