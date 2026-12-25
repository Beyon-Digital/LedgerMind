import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  configureClientEnvironment,
  resetClientEnvironment,
  type TaxRegistration,
} from "@finops/api-client";

import { clearWorkspace, resolveActiveWorkspace } from "../../lib/active-workspace";
import {
  GST18,
  GST5,
  docLine,
  draftPreview,
  gstRegistration,
  inputCredit,
  taxLine,
} from "../suite/lineTaxFixtures";
import { BillNewPage } from "./BillNewPage";

const unresolvedLine = taxLine({
  line_key: "line-1",
  tax_source: "UNRESOLVED",
  outcome: "unresolved",
  outcome_reason: "missing_fact:item_category",
  tax_code: null,
  components: [],
  tax: "0.0000",
  candidates: [GST5, GST18],
  determined_tax_code: null,
});

const TENANT = "bill-new-tenant";
const json = (data: unknown, status = 200) =>
  new Response(JSON.stringify(data), { status, headers: { "content-type": "application/json" } });
const receipt = (state: string, extra: Record<string, unknown> = {}) =>
  json({ receipt: { state, ...extra }, effects: [] });

const party = (id: string, name: string, email: string | null = null) => ({
  party_id: id,
  display_name: name,
  party_kind: "ORGANIZATION",
  status: "ACTIVE",
  external_ref: null,
  roles: ["VENDOR"],
  email,
  phone: null,
  tax_id: null,
  row_version: 1,
  sort_key: name,
});
const BILL = (id: string, extra: Record<string, unknown> = {}) => ({
  bill_id: id,
  duplicate_state: "NONE",
  ...extra,
});

interface Call {
  path: string;
  url: URL;
  body: { idempotency_key?: string; payload?: Record<string, unknown> } | null;
  headers: Headers;
}
let calls: Call[];
let vendors: ReturnType<typeof party>[];
let draftReply: () => Response;
let registerReply: () => Response;
let createReply: () => Response;
let updateReply: () => Response;
let registrations: TaxRegistration[];
let previewReply: () => ReturnType<typeof draftPreview>;
let client: QueryClient;

/** The saved bill draft the tax panel reads when the tax rules refuse to register it. */
const DRAFT_HEADER = {
  header_id: "hdr-1",
  kind: "BILL",
  status: "DRAFT",
  book_id: "book-1",
  currency: "INR",
  row_version: 2,
};

const commands = (op: string) => calls.filter((c) => c.path.endsWith(`/commands/${op}`));
const order = () =>
  calls.filter((c) => c.path.includes("/commands/")).map((c) => c.path.split("/commands/")[1]);

const registered = (billId = "bill-1") =>
  receipt("SUCCEEDED", {
    result: { bill: BILL(billId), created: true, duplicate_conflict: false },
  });

beforeEach(() => {
  calls = [];
  vendors = [party("v-1", "Acme Supplies", "ap@acme.test"), party("v-2", "Globex")];
  draftReply = () => receipt("SUCCEEDED", { result: { header_id: "hdr-1" } });
  registerReply = () => registered();
  createReply = () => receipt("SUCCEEDED", { result: { party_id: "v-3" } });
  updateReply = () => receipt("SUCCEEDED", { result: {} });
  previewReply = () => draftPreview([unresolvedLine]);
  registrations = [];
  clearWorkspace();
  resolveActiveWorkspace({
    tenant_mappings: [{ tenant_id: TENANT }],
    active_tenant_context: TENANT,
  });
  window.history.replaceState({}, "", "/app/money/bills/new");
  configureClientEnvironment({
    apiBaseUrl: "http://finance.test",
    getAccessToken: () => "test",
    getTenantId: () => TENANT,
    fetchImpl: vi.fn(async (input: RequestInfo | URL, init: RequestInit = {}) => {
      const url = new URL(String(input));
      const path = url.pathname;
      const body = typeof init.body === "string" ? JSON.parse(init.body) : null;
      calls.push({ path, url, body, headers: new Headers(init.headers) });
      if (path.endsWith("/context/active_primary_book")) return json({ ok: true, data: "book-1" });
      if (path === "/api/v1/preferences")
        return json({
          base_currency: "INR",
          country: "IN",
          fiscal_year_start_month: 4,
          business_type: "SERVICES",
          version: 1,
          updated_at: "2026-11-01T00:00:00+00:00",
        });
      if (path.endsWith("/tax/registrations"))
        return json({ ok: true, data: { registrations, can_configure: true } });
      if (path.endsWith("/commercial/search_parties")) {
        const q = (url.searchParams.get("q") ?? "").toLowerCase();
        return json({
          ok: true,
          data: {
            items: vendors.filter((v) => v.display_name.toLowerCase().includes(q)),
            next_cursor: null,
          },
        });
      }
      if (path.endsWith("/core/search_accounts"))
        return json({
          ok: true,
          data: {
            items: [
              {
                id: "acc-1",
                account_number: "6100",
                account_name: "Office supplies",
                account_type: "EXPENSE",
                is_active: true,
              },
            ],
            next_cursor: null,
          },
        });
      if (path.endsWith("/commercial/list_beneficiaries"))
        return json({
          ok: true,
          data: {
            items: [
              {
                beneficiary_id: "ben-1",
                party_id: "v-1",
                label: "Main account",
                currency: "INR",
                account_display: "****7890",
                status: "ACTIVE",
                current_revision: 1,
                row_version: 1,
              },
            ],
          },
        });
      if (path.endsWith("/reads/commercial/get_header"))
        return json({ ok: true, data: DRAFT_HEADER });
      if (path.endsWith("/reads/commercial/list_lines"))
        return json({
          ok: true,
          data: { items: [docLine({ line_id: "line-1", header_id: "hdr-1" })], next_cursor: null },
        });
      if (path.endsWith("/reads/commercial/preview_totals"))
        return json({ ok: true, data: previewReply() });
      if (path.endsWith("/commands/commercial.document.update")) return updateReply();
      if (path.endsWith("/commands/commercial.document.draft")) return draftReply();
      if (path.endsWith("/commands/payables.bill.register")) return registerReply();
      if (path.endsWith("/commands/commercial.party.create")) return createReply();
      if (path.includes("/outcomes/"))
        return json({ found: false, status: "unknown_or_ambiguous" });
      throw new Error(`Unexpected transport call: ${path}`);
    }) as typeof fetch,
  });
  client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
});

afterEach(() => {
  cleanup();
  client?.clear();
  clearWorkspace();
  resetClientEnvironment();
  vi.restoreAllMocks();
});

function mount() {
  return render(
    <QueryClientProvider client={client}>
      <BillNewPage />
    </QueryClientProvider>,
  );
}

const saveButton = () => screen.getByRole("button", { name: /^(Save|Try again|Saving)$/ });

async function pickVendor(user: ReturnType<typeof userEvent.setup>, name = "Acme Supplies") {
  await user.click(await screen.findByRole("combobox", { name: /Vendor$|Vendor \(required\)/ }));
  await user.click(await screen.findByRole("option", { name: new RegExp(name) }));
}

async function fillBill(user: ReturnType<typeof userEvent.setup>) {
  await pickVendor(user);
  await user.type(screen.getByLabelText(/Vendor invoice number/), "INV-1001");
  fireEvent.change(screen.getByLabelText(/Invoice date/), { target: { value: "2026-11-10" } });
  const line = within(screen.getByRole("group", { name: "Line 1" }));
  await user.type(line.getByLabelText(/Description/), "Printer paper");
  await user.clear(line.getByLabelText(/Quantity/));
  await user.type(line.getByLabelText(/Quantity/), "3");
  await user.type(line.getByLabelText(/Unit price/), "12.50");
}

async function openDetails(user: ReturnType<typeof userEvent.setup>) {
  await user.click(screen.getByRole("button", { name: "More details" }));
}

async function waitForBook() {
  await waitFor(() => expect(saveButton()).toBeEnabled());
}

describe("bill entry form", () => {
  it("saves the draft then registers it, and opens the bill for review", async () => {
    const user = userEvent.setup();
    mount();
    await waitForBook();
    await fillBill(user);
    const line = within(screen.getByRole("group", { name: "Line 1" }));
    await user.click(line.getByRole("combobox", { name: /Expense account/ }));
    await user.click(await screen.findByRole("option", { name: /Office supplies/ }));
    await openDetails(user);
    await user.click(screen.getByRole("combobox", { name: /Payee bank account/ }));
    await user.click(await screen.findByRole("option", { name: /Main account/ }));
    fireEvent.change(screen.getByLabelText(/Due date/), { target: { value: "2026-12-10" } });
    await user.type(screen.getByLabelText(/^Memo/), "November supplies");

    await user.click(saveButton());

    await waitFor(() => expect(window.location.pathname).toBe("/app/money/bills/bill-1"));
    expect(order()).toEqual(["commercial.document.draft", "payables.bill.register"]);
    const draft = commands("commercial.document.draft")[0]!;
    expect(draft.headers.get("x-book-id")).toBe("book-1");
    expect(draft.body!.payload).toMatchObject({
      kind: "BILL",
      party_id: "v-1",
      book_id: "book-1",
      currency: "INR",
      due_date: "2026-12-10",
      memo: "November supplies",
      source_channel: "WEB",
      lines: [
        {
          description: "Printer paper",
          quantity: "3",
          unit_price: "12.50",
          account_id: "acc-1",
          tax_code: null,
        },
      ],
    });
    const register = commands("payables.bill.register")[0]!;
    expect(register.body!.payload).toEqual({
      header_id: "hdr-1",
      vendor_reference: "INV-1001",
      vendor_invoice_date: "2026-11-10",
      evidence_id: null,
      beneficiary_id: "ben-1",
      allow_ref_collision: false,
    });
  });

  it("shows vendor names, never identifiers, and defaults the currency to the workspace's", async () => {
    const user = userEvent.setup();
    mount();
    await waitForBook();
    // Only what the next decision needs is shown; the rest is one tap away.
    expect(screen.queryByLabelText(/Due date/)).toBeNull();
    expect(screen.queryByRole("combobox", { name: /Currency/ })).toBeNull();
    await openDetails(user);
    await waitFor(() =>
      expect(screen.getByRole("combobox", { name: /Currency/ })).toHaveTextContent("INR"),
    );
    await user.click(screen.getByRole("combobox", { name: /Vendor$|Vendor \(required\)/ }));
    expect(await screen.findByRole("option", { name: /Globex/ })).toBeVisible();
    expect(screen.queryByText("v-2")).toBeNull();
    const search = calls.find((c) => c.path.endsWith("/commercial/search_parties"))!;
    expect(search.url.searchParams.get("role")).toBe("VENDOR");
  });

  it("defaults a blank memo to the invoice number and omits an empty due date", async () => {
    const user = userEvent.setup();
    mount();
    await waitForBook();
    await fillBill(user);
    await user.click(saveButton());
    await waitFor(() => expect(commands("payables.bill.register")).toHaveLength(1));
    const payload = commands("commercial.document.draft")[0]!.body!.payload!;
    expect(payload.memo).toBe("Vendor bill INV-1001");
    expect(payload.due_date).toBeNull();
  });

  it("adds and removes lines but keeps at least one", async () => {
    const user = userEvent.setup();
    mount();
    await waitForBook();
    expect(screen.getByRole("button", { name: "Remove line 1" })).toBeDisabled();
    await user.click(screen.getByRole("button", { name: "Add line" }));
    expect(screen.getByRole("group", { name: "Line 2" })).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Remove line 1" }));
    expect(screen.queryByRole("group", { name: "Line 2" })).toBeNull();
    expect(screen.getByRole("group", { name: "Line 1" })).toBeVisible();
  });
});

describe("validation", () => {
  it("names each missing field and sends nothing", async () => {
    const user = userEvent.setup();
    mount();
    await waitForBook();
    await user.click(saveButton());
    expect(await screen.findByText("Choose the vendor this bill is from.")).toBeVisible();
    expect(screen.getByText("Enter the vendor's invoice number.")).toBeVisible();
    expect(screen.getByText("Enter the invoice date.")).toBeVisible();
    expect(screen.getByText("Describe what was billed.")).toBeVisible();
    expect(screen.getByText("Enter the unit price.")).toBeVisible();
    expect(screen.getByText("Fix the fields marked below, then save again.")).toBeVisible();
    expect(order()).toEqual([]);
  });

  it("rejects zero, negative and over-precise amounts and a due date before the invoice", async () => {
    const user = userEvent.setup();
    mount();
    await waitForBook();
    await fillBill(user);
    const line = within(screen.getByRole("group", { name: "Line 1" }));
    const price = line.getByLabelText(/Unit price/);
    await user.clear(price);
    await user.type(price, "0");
    await user.click(saveButton());
    expect(await screen.findByText("The unit price must be more than zero.")).toBeVisible();
    await user.clear(price);
    await user.type(price, "-4");
    expect(await screen.findByText(/Use digits and a decimal point only/)).toBeVisible();
    await user.clear(price);
    await user.type(price, "1.23456");
    expect(
      await screen.findByText("Use at most 4 decimal places for the unit price."),
    ).toBeVisible();
    await user.clear(price);
    await user.type(price, "10");
    await openDetails(user);
    fireEvent.change(screen.getByLabelText(/Due date/), { target: { value: "2026-11-01" } });
    expect(await screen.findByText("The due date can't be before the invoice date.")).toBeVisible();
    expect(order()).toEqual([]);
  });
});

describe("folded details", () => {
  it("opens them on save when one of them needs fixing, keeping the value", async () => {
    const user = userEvent.setup();
    mount();
    await waitForBook();
    await fillBill(user);
    await openDetails(user);
    fireEvent.change(screen.getByLabelText(/Due date/), { target: { value: "2026-11-01" } });
    await openDetails(user);
    expect(screen.queryByLabelText(/Due date/)).toBeNull();
    await user.click(saveButton());
    expect(await screen.findByText("The due date can't be before the invoice date.")).toBeVisible();
    expect(screen.getByLabelText(/Due date/)).toHaveValue("2026-11-01");
    expect(order()).toEqual([]);
  });

  it("offers the payee bank account only once a vendor is chosen, and an item for each line", async () => {
    const user = userEvent.setup();
    mount();
    await waitForBook();
    await openDetails(user);
    expect(screen.queryByRole("combobox", { name: /Payee bank account/ })).toBeNull();
    expect(screen.queryByText("Choose a vendor first")).toBeNull();
    await user.click(screen.getByRole("button", { name: "Add line" }));
    expect(screen.getByRole("combobox", { name: "Item for line 1" })).toBeVisible();
    expect(screen.getByRole("combobox", { name: "Item for line 2" })).toBeVisible();
    await pickVendor(user);
    expect(await screen.findByRole("combobox", { name: /Payee bank account/ })).toBeVisible();
  });
});

describe("adding a vendor", () => {
  it("creates a VENDOR party and selects it without submitting the bill", async () => {
    const user = userEvent.setup();
    mount();
    await waitForBook();
    await user.click(screen.getByRole("combobox", { name: /Vendor$|Vendor \(required\)/ }));
    await user.click(await screen.findByRole("button", { name: "Add vendor" }));
    const dialog = await screen.findByRole("dialog", { name: "Add vendor" });
    await user.type(within(dialog).getByLabelText(/Name/), "Initech");
    await user.type(within(dialog).getByLabelText(/Email/), "ap@initech.test");
    await user.click(within(dialog).getByRole("button", { name: "Save vendor" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(screen.getByRole("combobox", { name: /Vendor$|Vendor \(required\)/ })).toHaveTextContent(
      "Initech",
    );
    const payload = commands("commercial.party.create")[0]!.body!.payload!;
    expect(payload).toMatchObject({
      display_name: "Initech",
      party_kind: "ORGANIZATION",
      roles: ["VENDOR"],
      channels: [{ channel: "EMAIL", channel_value: "ap@initech.test", is_primary: true }],
    });
    // The dialog's submit must not leak into the bill form.
    expect(commands("commercial.document.draft")).toHaveLength(0);
    expect(screen.queryByText("Choose the vendor this bill is from.")).toBeNull();
  });

  it("asks for a name and shows a refusal inline without selecting anyone", async () => {
    createReply = () => receipt("FAILED", { error_reason: "That vendor name is already in use." });
    const user = userEvent.setup();
    mount();
    await waitForBook();
    await user.click(screen.getByRole("combobox", { name: /Vendor$|Vendor \(required\)/ }));
    await user.click(await screen.findByRole("button", { name: "Add vendor" }));
    const dialog = await screen.findByRole("dialog", { name: "Add vendor" });
    await user.click(within(dialog).getByRole("button", { name: "Save vendor" }));
    expect(await within(dialog).findByText("Enter the vendor's name.")).toBeVisible();
    expect(commands("commercial.party.create")).toHaveLength(0);
    await user.type(within(dialog).getByLabelText(/Name/), "Acme Supplies");
    await user.click(within(dialog).getByRole("button", { name: "Save vendor" }));
    expect(await within(dialog).findByText("That vendor name is already in use.")).toBeVisible();
    expect(
      screen.getByRole("combobox", { name: /Vendor$|Vendor \(required\)/, hidden: true }),
    ).toHaveTextContent("Choose a vendor");
  });
});

describe("failures", () => {
  it("shows a refused draft inline, creates nothing, and a corrected retry goes through", async () => {
    draftReply = () =>
      receipt("DENIED", { error_reason: "You can't enter bills in this workspace." });
    const user = userEvent.setup();
    mount();
    await waitForBook();
    await fillBill(user);
    await user.click(saveButton());
    expect(
      await screen.findByText("Nothing was saved. You can't enter bills in this workspace."),
    ).toBeVisible();
    expect(order()).toEqual(["commercial.document.draft"]);
    expect(window.location.pathname).toBe("/app/money/bills/new");

    draftReply = () => receipt("SUCCEEDED", { result: { header_id: "hdr-9" } });
    await user.click(saveButton());
    await waitFor(() => expect(window.location.pathname).toBe("/app/money/bills/bill-1"));
    expect(order()).toEqual([
      "commercial.document.draft",
      "commercial.document.draft",
      "payables.bill.register",
    ]);
  });

  it("keeps the saved draft when registering fails and retries only the register step", async () => {
    registerReply = () =>
      receipt("FAILED", { error_reason: "The invoice date is in a closed period." });
    const user = userEvent.setup();
    mount();
    await waitForBook();
    await fillBill(user);
    await user.click(saveButton());
    expect(
      await screen.findByText(
        "Your draft is saved, but the bill isn't registered yet. The invoice date is in a closed period.",
      ),
    ).toBeVisible();
    expect(window.location.pathname).toBe("/app/money/bills/new");
    // The draft's fields are frozen; the register details stay editable.
    const line = within(screen.getByRole("group", { name: "Line 1" }));
    expect(line.getByLabelText(/Description/)).toBeDisabled();
    expect(screen.getByLabelText(/Vendor invoice number/)).toBeEnabled();
    expect(screen.getByRole("button", { name: "Try again" })).toBeVisible();

    registerReply = () => registered("bill-2");
    await user.click(screen.getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(window.location.pathname).toBe("/app/money/bills/bill-2"));
    expect(commands("commercial.document.draft")).toHaveLength(1);
    expect(commands("payables.bill.register")).toHaveLength(2);
    expect(commands("payables.bill.register")[1]!.body!.payload!.header_id).toBe("hdr-1");
  });

  it("says which line needs a tax code, lets the person choose it, and registers on the next try", async () => {
    registerReply = () =>
      receipt("FAILED", { error_code: "FORBIDDEN", error_reason: "tax_unresolved:1" });
    const user = userEvent.setup();
    mount();
    await waitForBook();
    await fillBill(user);
    await user.click(saveButton());
    expect(
      await screen.findByText(
        "Your draft is saved, but the bill isn't registered yet. Line 1 needs a tax code before you can register.",
      ),
    ).toBeVisible();
    expect(screen.queryByText(/tax_unresolved/)).toBeNull();

    // The saved draft's tax is open for choosing, right here.
    const heading = await screen.findByRole("heading", { name: "Tax by line" });
    const section = heading.closest("section")!;
    await user.click(
      await within(section).findByRole("button", { name: "Choose a tax code for line 1" }),
    );
    const dialog = await screen.findByRole("dialog", { name: "Choose a tax code for line 1" });
    await user.click(within(dialog).getByRole("combobox", { name: /Tax code/ }));
    await user.click(await screen.findByRole("option", { name: /^Suggested: GST18/ }));
    previewReply = () =>
      draftPreview([taxLine({ line_key: "line-1", tax_source: "MANUAL", tax_code: "GST18" })]);
    await user.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(commands("commercial.document.update")).toHaveLength(1));
    expect(commands("commercial.document.update")[0]!.body!.payload).toMatchObject({
      header_id: "hdr-1",
      expected_version: 2,
      lines: [{ tax_code: "GST18", description: "Consulting services" }],
    });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(within(section).queryByText(/needs a tax code/)).toBeNull();

    registerReply = () => registered("bill-3");
    await user.click(screen.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(window.location.pathname).toBe("/app/money/bills/bill-3"));
    expect(commands("commercial.document.draft")).toHaveLength(1);
    expect(commands("payables.bill.register")).toHaveLength(2);
  });

  it("keeps the tax panel out of the way when registering fails for any other reason", async () => {
    registerReply = () =>
      receipt("FAILED", { error_reason: "The invoice date is in a closed period." });
    const user = userEvent.setup();
    mount();
    await waitForBook();
    await fillBill(user);
    await user.click(saveButton());
    await screen.findByText(/closed period/);
    expect(screen.queryByRole("heading", { name: "Tax by line" })).toBeNull();
    expect(calls.some((c) => c.path.endsWith("/commercial/preview_totals"))).toBe(false);
  });

  it("replays the same keys after a lost response so no second bill is created", async () => {
    let registerAttempts = 0;
    registerReply = () => {
      registerAttempts += 1;
      // The first save loses its response (and the same-key replay); the retry lands.
      if (registerAttempts <= 2) throw new TypeError("Response lost");
      return registered("bill-3");
    };
    const user = userEvent.setup();
    mount();
    await waitForBook();
    await fillBill(user);
    await user.click(saveButton());
    expect(
      await screen.findByText(/Your draft is saved, but the bill isn't registered yet/),
    ).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(window.location.pathname).toBe("/app/money/bills/bill-3"));
    expect(commands("commercial.document.draft")).toHaveLength(1);
    const keys = new Set(commands("payables.bill.register").map((c) => c.body!.idempotency_key));
    expect(keys.size).toBe(1);
  });

  it("replays the same draft key when the draft response is lost", async () => {
    let draftAttempts = 0;
    draftReply = () => {
      draftAttempts += 1;
      if (draftAttempts <= 2) throw new TypeError("Response lost");
      return receipt("SUCCEEDED", { result: { header_id: "hdr-1" } });
    };
    const user = userEvent.setup();
    mount();
    await waitForBook();
    await fillBill(user);
    await user.click(saveButton());
    expect(await screen.findByText(/^Nothing was saved\./)).toBeVisible();
    expect(commands("payables.bill.register")).toHaveLength(0);
    await user.click(saveButton());
    await waitFor(() => expect(window.location.pathname).toBe("/app/money/bills/bill-1"));
    const keys = new Set(commands("commercial.document.draft").map((c) => c.body!.idempotency_key));
    expect(keys.size).toBe(1);
  });

  it("says a clashing vendor invoice number is a duplicate, in words, and offers the existing bill", async () => {
    registerReply = () =>
      receipt("SUCCEEDED", {
        result: {
          bill: null,
          created: false,
          duplicate_conflict: true,
          duplicate_of_bill_id: "bill-0",
          work_item_id: "wi-1",
        },
      });
    const user = userEvent.setup();
    mount();
    await waitForBook();
    await fillBill(user);
    await user.click(saveButton());
    expect(
      await screen.findByText(
        /You already have a bill from Acme Supplies with the reference "INV-1001"/,
      ),
    ).toBeVisible();
    expect(window.location.pathname).toBe("/app/money/bills/new");
    await user.click(screen.getByRole("button", { name: "Change the reference" }));
    expect(screen.getByLabelText(/Vendor invoice number/)).toHaveFocus();
    await user.click(screen.getByRole("button", { name: "Open the existing bill" }));
    expect(window.location.pathname).toBe("/app/money/bills/bill-0");
  });

  it("goes to the existing duplicate page when the server flags a likely duplicate", async () => {
    registerReply = () =>
      receipt("SUCCEEDED", {
        result: {
          bill: BILL("bill-4", { duplicate_state: "SUSPECT" }),
          created: true,
          duplicate_conflict: false,
          suspect_of_bill_id: "bill-0",
        },
      });
    const user = userEvent.setup();
    mount();
    await waitForBook();
    await fillBill(user);
    await user.click(saveButton());
    await waitFor(() => expect(window.location.pathname).toBe("/app/money/bills/bill-4/duplicate"));
  });

  it("says so when the same bill was already entered instead of silently opening it", async () => {
    registerReply = () =>
      receipt("SUCCEEDED", {
        result: {
          bill: BILL("bill-0"),
          created: false,
          deduplicated: true,
          duplicate_of_bill_id: "bill-0",
          duplicate_conflict: false,
        },
      });
    const user = userEvent.setup();
    mount();
    await waitForBook();
    await fillBill(user);
    await user.click(saveButton());
    expect(await screen.findByText(/so no second bill was created/)).toBeVisible();
    expect(window.location.pathname).toBe("/app/money/bills/new");
    await user.click(screen.getByRole("button", { name: "Open the bill" }));
    expect(window.location.pathname).toBe("/app/money/bills/bill-0");
  });

  it("lets the user edit the details after the draft was saved", async () => {
    registerReply = () => receipt("FAILED", { error_reason: "Try later." });
    const user = userEvent.setup();
    mount();
    await waitForBook();
    await fillBill(user);
    await user.click(saveButton());
    await screen.findByText(/Your draft is saved/);
    await user.click(screen.getByRole("button", { name: "Edit details" }));
    const line = within(screen.getByRole("group", { name: "Line 1" }));
    expect(line.getByLabelText(/Description/)).toBeEnabled();
    expect(screen.getByRole("button", { name: "Save" })).toBeVisible();
  });
});

describe("GST that goes to cost", () => {
  const cost = taxLine({
    line_key: "line-1",
    input_credit: inputCredit({ eligibility: "UNREVIEWED", unevaluated: ["motor-vehicles"] }),
  });

  it("is shown before the bill is registered, and can be claimed with a reason", async () => {
    registrations = [gstRegistration()];
    previewReply = () =>
      draftPreview([cost], { input_credit_checked: true, reverse_charge_override: null });
    const user = userEvent.setup();
    mount();
    await waitForBook();
    await fillBill(user);
    await user.click(saveButton());

    expect(await screen.findByText(/^Not reviewed: posted to cost/)).toHaveTextContent(
      "Not reviewed: posted to cost · ₹180.00",
    );
    expect(screen.getByText("Not saved yet. Check the tax, then save.")).toBeVisible();
    expect(screen.getByText("GST added to cost").nextSibling).toHaveTextContent("₹180.00");
    expect(order()).toEqual(["commercial.document.draft"]);

    await user.click(screen.getByRole("button", { name: "Change GST credit for line 1" }));
    const dialog = await screen.findByRole("dialog", { name: "GST credit for line 1" });
    expect(within(dialog).getByRole("radio", { name: "Claim the credit" })).toBeChecked();
    await user.type(within(dialog).getByLabelText(/Reason/), "short");
    await user.click(within(dialog).getByRole("button", { name: "Save" }));
    expect(within(dialog).getByText("Use at least 10 characters.")).toBeVisible();
    expect(commands("commercial.document.update")).toHaveLength(0);
    await user.type(within(dialog).getByLabelText(/Reason/), " trip for a client visit");
    previewReply = () =>
      draftPreview(
        [
          {
            ...cost,
            input_credit: inputCredit({
              overridden: true,
              override_reason: "short trip for a client visit",
            }),
          },
        ],
        { input_credit_checked: true, reverse_charge_override: null },
      );
    await user.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(commands("commercial.document.update")).toHaveLength(1));
    expect(commands("commercial.document.update")[0]!.body!.payload).toMatchObject({
      expected_version: 2,
      lines: [{ itc_override: { outcome: "ELIGIBLE", reason: "short trip for a client visit" } }],
    });
    expect(await screen.findByText("Eligible credit")).toBeVisible();

    await user.click(saveButton());
    await waitFor(() => expect(window.location.pathname).toBe("/app/money/bills/bill-1"));
    expect(commands("commercial.document.draft")).toHaveLength(1);
  });

  it("does not hold up a bill whose GST can be claimed", async () => {
    registrations = [gstRegistration()];
    previewReply = () => draftPreview([{ ...cost, input_credit: inputCredit() }]);
    const user = userEvent.setup();
    mount();
    await waitForBook();
    await fillBill(user);
    await user.click(saveButton());
    await waitFor(() => expect(window.location.pathname).toBe("/app/money/bills/bill-1"));
  });

  it("lets the person say who pays the GST", async () => {
    registrations = [gstRegistration()];
    previewReply = () => draftPreview([cost], { reverse_charge_override: null });
    const user = userEvent.setup();
    mount();
    await waitForBook();
    await fillBill(user);
    await user.click(saveButton());
    await user.click(await screen.findByRole("button", { name: "Change who pays the GST" }));
    const dialog = await screen.findByRole("dialog", { name: "Who pays the GST" });
    expect(within(dialog).getByRole("radio", { name: "You pay it: reverse charge" })).toBeChecked();
    await user.type(within(dialog).getByLabelText(/Reason/), "Notified service, no GST charged");
    updateReply = () => receipt("DENIED", { error_reason: "reverse_charge_requires_pack_upgrade" });
    await user.click(within(dialog).getByRole("button", { name: "Save" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent(
      "Update the GST registration in Taxes to use reverse charge.",
    );
    expect(commands("commercial.document.update")[0]!.body!.payload).toMatchObject({
      tax_inputs: {
        reverse_charge: { value: true, reason: "Notified service, no GST charged" },
      },
    });
    expect(commands("commercial.document.update")[0]!.body!.payload).not.toHaveProperty("lines");
  });
});
