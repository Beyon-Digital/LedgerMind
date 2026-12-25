import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { configureClientEnvironment, resetClientEnvironment } from "@finops/api-client";

import { InvoiceDetailPage } from "./InvoiceDetailPage";
import { InvoiceIssuedPage } from "./InvoiceIssuedPage";
import { InvoiceReviewPage } from "./InvoiceReviewPage";
import { ReceiptRecordedPage } from "./ReceiptRecordedPage";
import { todayIsoDate } from "./model";

const TENANT = "changes-tenant";
const HEADER_ID = "11111111-1111-4111-8111-111111111111";
const BOOK_ID = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
const SETTLEMENT_ID = "22222222-2222-4222-8222-222222222222";
const PAYMENT_ID = "33333333-3333-4333-8333-333333333333";
const LINE_ID = "44444444-4444-4444-8444-444444444444";

const json = (data: unknown, status = 200) =>
  new Response(JSON.stringify(data), { status, headers: { "content-type": "application/json" } });
const ok = (data: unknown) => json({ ok: true, data });

const HEADER = {
  header_id: HEADER_ID,
  entity_id: "e1",
  kind: "INVOICE",
  status: "ISSUED",
  party_id: "p1",
  book_id: BOOK_ID,
  series_id: null,
  document_number: "INV-0042",
  temporary_ref: "DRAFT-0042",
  sequence_number: 42,
  accounting_date: "2026-11-02",
  issue_date: "2026-11-02",
  due_date: "2026-12-02",
  currency: "USD",
  payment_terms_id: null,
  extended_total: "100.0000",
  discount_total: "0.0000",
  net_total: "100.0000",
  tax_total: "20.0000",
  gross_total: "120.0000",
  rounding_residual: "0.0000",
  memo: "",
  source_channel: "WEB",
  issued_at: "2026-11-02T12:00:00Z",
  journal_id: "j1",
  row_version: 7,
};

const LINE = {
  line_id: LINE_ID,
  header_id: HEADER_ID,
  ordinal: 1,
  description: "Design work",
  catalog_item_id: null,
  quantity: "1.0000",
  unit_price: "100.0000",
  discount_percent: "0.0000",
  extended: "100.0000",
  line_discount: "0.0000",
  tax_base: "100.0000",
  net_amount: "100.0000",
  tax_amount: "20.0000",
  gross_amount: "120.0000",
  tax_code: "VAT",
  tax_mode: null,
  uom_code: null,
  account_id: null,
  dimension_set_id: null,
  source_line_ref: null,
};

const OPEN_ITEM = {
  open_item_id: "oi1",
  origin_header_id: HEADER_ID,
  party_id: "p1",
  book_id: BOOK_ID,
  document_number: "INV-0042",
  currency: "USD",
  original_amount: "120.0000",
  posted_date: "2026-11-02",
  due_date: "2026-12-02",
  lifecycle: "OPEN",
  dispute_state: "NONE",
  dispute_reason: null,
  promised_date: null,
  allocated_total: "0.0000",
  open_amount: "120.0000",
  settled_at: null,
  close_kind: null,
  row_version: 1,
};

// A workspace with no determining registration: lines keep their own code and
// carry no source, so the tax section shows the code as before.
const PREVIEW = {
  header_id: HEADER_ID,
  tax: {
    engaged: false,
    tax_date: "2026-11-02",
    tax_date_source: "today",
    place_of_supply_override: null,
  },
  lines: [
    {
      line_key: LINE_ID,
      extended: "100.0000",
      line_discount: "0.0000",
      doc_discount_share: "0.0000",
      tax_base: "100.0000",
      net: "100.0000",
      tax: "20.0000",
      gross: "120.0000",
      tax_code: "VAT",
      components: [{ name: "VAT", rate: "20", account_number: "2200", tax_amount: "20.0000" }],
      tax_source: "NOT_DETERMINED",
      determined_tax_code: null,
      tax_reason: null,
      outcome: null,
      outcome_reason: "no_determining_registration",
      place_of_supply: null,
      supply: null,
      jurisdiction: null,
      unknown: [],
      candidates: [],
      other_codes: [],
      stale: false,
    },
  ],
  extended_total: "100.0000",
  discount_total: "0.0000",
  net_total: "100.0000",
  tax_total: "20.0000",
  gross_total: "120.0000",
  residual_net: "0.0000",
};

const SETTLEMENT = {
  settlement: {
    settlement_id: SETTLEMENT_ID,
    kind: "RECEIPT",
    source_ref: "RCPT-9",
    party_id: "p1",
    book_id: BOOK_ID,
    currency: "USD",
    declared_total: "120.0000",
    allocated_total: "120.0000",
    residual: "0.0000",
    accounting_date: "2026-11-05",
    journal_id: "j2",
    lifecycle: "OPEN",
  },
  allocations: [],
};

const receipt = (operation: string, state: string, extra: Record<string, unknown> = {}) =>
  json({
    ok: true,
    operation,
    replayed: false,
    state,
    receipt: { state, ...extra },
    effects: [],
  });

interface Seen {
  path: string;
  body: Record<string, unknown> | null;
  bookHeader: string | null;
}

let client: QueryClient;
let seen: Seen[];
let overrides: Record<string, () => Response>;
let headerData: Record<string, unknown>;
let paymentData: Record<string, unknown> | null;

const commands = () => seen.filter((s) => s.path.includes("/commands/"));

beforeEach(() => {
  seen = [];
  overrides = {};
  headerData = { ...HEADER };
  paymentData = {
    payment_id: PAYMENT_ID,
    book_id: BOOK_ID,
    settlement_id: SETTLEMENT_ID,
    lifecycle: "RECORDED",
  };
  configureClientEnvironment({
    apiBaseUrl: "http://finance.test",
    getAccessToken: () => "test",
    getTenantId: () => TENANT,
    fetchImpl: vi.fn(async (input, init) => {
      const url = new URL(String(input));
      const body = typeof init?.body === "string" ? JSON.parse(init.body) : null;
      seen.push({
        path: url.pathname,
        body,
        bookHeader: new Headers(init?.headers).get("x-book-id"),
      });
      const name = url.pathname.replace("/api/v2/finance/", "");
      if (overrides[name]) return overrides[name]();
      switch (name) {
        case "reads/commercial/get_header":
          return ok(headerData);
        case "reads/commercial/list_lines":
          return ok({ items: [LINE], next_cursor: null });
        case "reads/receivables/get_open_item_by_header":
          return ok({ item: OPEN_ITEM, allocations: [] });
        case "reads/receivables/get_schedule":
          return ok(null);
        case "reads/commercial/list_contacts":
          return ok({
            items: [{ id: "p1", kind: "CUSTOMER", name: "Harbour Cafe", party_id: "p1" }],
            next_cursor: null,
          });
        case "reads/commercial/preview_totals":
          return ok(PREVIEW);
        case "reads/receivables/get_settlement":
          return ok(SETTLEMENT);
        case "reads/settlements/get_payment_by_settlement":
          return ok(paymentData);
        default:
          if (name.startsWith("commands/")) {
            return receipt(name.slice("commands/".length), "SUCCEEDED", { result: {} });
          }
          return json({ error: { message: `unmocked ${name}` } }, 404);
      }
    }),
  });
  client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  window.history.pushState({}, "", `/app/money/invoices/${HEADER_ID}`);
});
afterEach(() => {
  cleanup();
  client.clear();
  resetClientEnvironment();
});

const wrap = (ui: React.ReactElement) =>
  render(<QueryClientProvider client={client}>{ui}</QueryClientProvider>);

async function openChangeDialog() {
  wrap(<InvoiceDetailPage tenant={TENANT} headerId={HEADER_ID} />);
  await userEvent.click(await screen.findByRole("button", { name: "Change this invoice" }));
  return screen.findByRole("dialog", { name: "Change this invoice" });
}

// ---------------------------------------------------------------------------
// A. Change this invoice
// ---------------------------------------------------------------------------

it("offers the change and print actions only on an issued invoice", async () => {
  wrap(<InvoiceDetailPage tenant={TENANT} headerId={HEADER_ID} />);
  expect(await screen.findByRole("button", { name: "Change this invoice" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Print or save as PDF" })).toBeInTheDocument();
  expect(screen.getByRole("link", { name: "Send" })).toHaveAttribute(
    "href",
    `/app/money/invoices/${HEADER_ID}/send`,
  );
});

it("shows neither void, credit nor print on a voided invoice", async () => {
  headerData = { ...HEADER, status: "VOID" };
  wrap(<InvoiceDetailPage tenant={TENANT} headerId={HEADER_ID} />);
  await screen.findByText("Voided");
  expect(screen.queryByRole("button", { name: "Change this invoice" })).toBeNull();
  expect(screen.queryByRole("button", { name: "Print or save as PDF" })).toBeNull();
});

const FULFILMENT = {
  header_id: HEADER_ID,
  state: "NOT_STARTED",
  fulfillment_version: 1,
  quantity_ordered: "2",
  quantity_fulfilled: "0",
  invoice_status: "ISSUED",
  book_id: BOOK_ID,
  invoice_number: "INV-0042",
  lines: [
    {
      line_id: LINE_ID,
      ordinal: 1,
      description: "Design work",
      uom_code: null,
      item_sku: "DES-1",
      item_name: "Design",
      quantity: "2",
      delivered_qty: "0",
      returned_qty: "0",
      to_deliver: "2",
    },
  ],
};

it("shows delivery on an issued invoice with goods tracked in stock, beside its one primary action", async () => {
  overrides["reads/sales/invoice_fulfilment"] = () => ok(FULFILMENT);
  overrides["reads/sales/list_deliveries"] = () => ok({ items: [], next_cursor: null });
  wrap(<InvoiceDetailPage tenant={TENANT} headerId={HEADER_ID} />);
  expect(await screen.findByText("Nothing delivered yet")).toBeInTheDocument();
  expect(screen.getByRole("heading", { name: "Delivery" })).toBeInTheDocument();
  const deliver = screen.getByRole("button", { name: "Deliver goods" });
  // Record payment stays the page's one filled action.
  expect(deliver.className).not.toContain("bg-accent");
  expect(seen.some((s) => s.path.endsWith("/reads/sales/invoice_fulfilment"))).toBe(true);
});

it("shows no delivery section on an invoice with no stock lines, a draft or a voided one", async () => {
  wrap(<InvoiceDetailPage tenant={TENANT} headerId={HEADER_ID} />);
  await screen.findByRole("button", { name: "Change this invoice" });
  await waitFor(() =>
    expect(seen.some((s) => s.path.endsWith("/reads/sales/invoice_fulfilment"))).toBe(true),
  );
  expect(screen.queryByRole("heading", { name: "Delivery" })).toBeNull();
  cleanup();
  client.clear();
  seen = [];
  headerData = { ...HEADER, status: "VOID" };
  overrides["reads/sales/invoice_fulfilment"] = () => ok(FULFILMENT);
  wrap(<InvoiceDetailPage tenant={TENANT} headerId={HEADER_ID} />);
  await screen.findByText("Voided");
  expect(screen.queryByRole("heading", { name: "Delivery" })).toBeNull();
  expect(seen.some((s) => s.path.endsWith("/reads/sales/invoice_fulfilment"))).toBe(false);
});

it("calls window.print from the print button", async () => {
  const print = vi.spyOn(window, "print").mockImplementation(() => {});
  wrap(<InvoiceDetailPage tenant={TENANT} headerId={HEADER_ID} />);
  await userEvent.click(await screen.findByRole("button", { name: "Print or save as PDF" }));
  expect(print).toHaveBeenCalledTimes(1);
  print.mockRestore();
});

it("puts the print button on the issued confirmation too", async () => {
  wrap(<InvoiceIssuedPage tenant={TENANT} headerId={HEADER_ID} />);
  expect(await screen.findByRole("button", { name: "Print or save as PDF" })).toBeInTheDocument();
});

it("hands focus back to the header action when the change dialog closes", async () => {
  await openChangeDialog();
  await userEvent.keyboard("{Escape}");
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  await waitFor(() =>
    expect(screen.getByRole("button", { name: "Change this invoice" })).toHaveFocus(),
  );
});

it("replaces the review step of an issued invoice, so Back does not bounce forward", async () => {
  window.history.pushState({}, "", `/app/money/invoices/${HEADER_ID}/review`);
  const entries = window.history.length;
  wrap(<InvoiceReviewPage tenant={TENANT} headerId={HEADER_ID} />);
  await waitFor(() => expect(window.location.pathname).toBe(`/app/money/invoices/${HEADER_ID}`));
  expect(window.history.length).toBe(entries);
});

it("offers each correction and requires a reason before sending anything", async () => {
  const dialog = await openChangeDialog();
  expect(within(dialog).getByText(/can’t be undone/)).toBeInTheDocument();
  expect(within(dialog).getByRole("radio", { name: "Void it" })).toBeChecked();
  expect(within(dialog).getByRole("radio", { name: /Issue a credit note/ })).toBeInTheDocument();
  expect(within(dialog).getByRole("radio", { name: /Cancel and replace/ })).toBeInTheDocument();
  expect(within(dialog).getByLabelText(/Accounting date/)).toHaveValue(todayIsoDate());

  await userEvent.click(within(dialog).getByRole("button", { name: "Void invoice" }));
  expect(await within(dialog).findByText("Say why you are changing this invoice.")).toBeVisible();
  expect(commands()).toHaveLength(0);
});

it("voids with the reason, date, version and book header, then confirms in words", async () => {
  overrides["commands/commercial.document.void"] = () =>
    receipt("commercial.document.void", "SUCCEEDED", {
      result: { header_id: HEADER_ID, status: "VOID", void_journal_id: "vj1" },
    });
  const dialog = await openChangeDialog();
  await userEvent.type(within(dialog).getByLabelText(/Reason/), "Wrong customer");
  fireEvent.change(within(dialog).getByLabelText(/Accounting date/), {
    target: { value: "2026-11-20" },
  });
  await userEvent.click(within(dialog).getByRole("button", { name: "Void invoice" }));

  await waitFor(() => expect(commands()).toHaveLength(1));
  const sent = commands()[0]!;
  expect(sent.path).toBe("/api/v2/finance/commands/commercial.document.void");
  expect(sent.bookHeader).toBe(BOOK_ID);
  expect(sent.body?.payload).toMatchObject({
    header_id: HEADER_ID,
    expected_version: 7,
    reason: "Wrong customer",
    accounting_date: "2026-11-20",
    book_id: BOOK_ID,
  });
  expect(await screen.findByRole("status")).toHaveTextContent("INV-0042 is voided");
});

it("issues a full credit note that mirrors the original", async () => {
  overrides["commands/commercial.document.correct"] = () =>
    receipt("commercial.document.correct", "SUCCEEDED", {
      result: {
        correction_header_id: "cn-1",
        document_number: "CN-0003",
        journal_id: "j9",
        original_header_id: HEADER_ID,
      },
    });
  const dialog = await openChangeDialog();
  await userEvent.click(within(dialog).getByRole("radio", { name: /Issue a credit note/ }));
  await userEvent.type(within(dialog).getByLabelText(/Reason/), "Goods returned");
  await userEvent.click(within(dialog).getByRole("button", { name: "Issue credit note" }));

  await waitFor(() => expect(commands()).toHaveLength(1));
  const sent = commands()[0]!;
  expect(sent.path).toBe("/api/v2/finance/commands/commercial.document.correct");
  expect(sent.bookHeader).toBe(BOOK_ID);
  expect(sent.body?.payload).toMatchObject({
    original_header_id: HEADER_ID,
    expected_original_version: 7,
    reason: "Goods returned",
    accounting_date: todayIsoDate(),
    correction_kind: "CREDIT_NOTE",
    source_channel: "WEB",
  });
  // No lines sent: the server mirrors the original's lines exactly.
  expect(sent.body?.payload).not.toHaveProperty("lines");
  expect(await screen.findByRole("status")).toHaveTextContent("Credit note CN-0003 issued");
  await userEvent.click(screen.getByRole("button", { name: "View credit note" }));
  expect(window.location.pathname).toBe("/app/sales/credit-notes/cn-1");
});

it("cancels and replaces, then opens the replacement invoice", async () => {
  overrides["commands/commercial.document.cancel_replace"] = () =>
    receipt("commercial.document.cancel_replace", "SUCCEEDED", {
      result: { replacement_header_id: "new-1", void_journal_id: "vj2" },
    });
  const dialog = await openChangeDialog();
  await userEvent.click(within(dialog).getByRole("radio", { name: /Cancel and replace/ }));
  await userEvent.type(within(dialog).getByLabelText(/Reason/), "Wrong amount");
  await userEvent.click(within(dialog).getByRole("button", { name: "Cancel and replace" }));

  await waitFor(() => expect(commands()).toHaveLength(1));
  const sent = commands()[0]!;
  expect(sent.path).toBe("/api/v2/finance/commands/commercial.document.cancel_replace");
  expect(sent.bookHeader).toBe(BOOK_ID);
  expect(sent.body?.payload).toMatchObject({
    original_document_id: HEADER_ID,
    expected_original_version: 7,
    void_reason: "Wrong amount",
    accounting_date: todayIsoDate(),
    book_id: BOOK_ID,
  });
  await waitFor(() => expect(window.location.pathname).toBe("/app/money/invoices/new-1"));
});

it.each([
  ["APPROVAL_REQUIRED", "series_requires_approval", "This invoice needs an approval first."],
  [
    "PERIOD_CLOSED",
    "period 2026-11 is closed",
    "That period is closed. Reopen it in Close, or pick a later date.",
  ],
  ["VERSION_CONFLICT", "document:1111", "This invoice changed. Reload and try again."],
])("shows %s inline in words and does not claim success", async (code, reason, words) => {
  overrides["commands/commercial.document.void"] = () =>
    receipt("commercial.document.void", "DENIED", { error_code: code, error_reason: reason });
  const dialog = await openChangeDialog();
  await userEvent.type(within(dialog).getByLabelText(/Reason/), "Mistake");
  await userEvent.click(within(dialog).getByRole("button", { name: "Void invoice" }));

  expect(await within(dialog).findByRole("alert")).toHaveTextContent(words);
  expect(screen.queryByRole("status")).toBeNull();
  expect(screen.getByRole("dialog")).toBeInTheDocument();
});

it("lets the person reload after a version conflict and retry with the fresh version", async () => {
  let attempt = 0;
  overrides["commands/commercial.document.void"] = () => {
    attempt += 1;
    return attempt === 1
      ? receipt("commercial.document.void", "FAILED", { error_code: "VERSION_CONFLICT" })
      : receipt("commercial.document.void", "SUCCEEDED", { result: { status: "VOID" } });
  };
  const dialog = await openChangeDialog();
  await userEvent.type(within(dialog).getByLabelText(/Reason/), "Mistake");
  await userEvent.click(within(dialog).getByRole("button", { name: "Void invoice" }));
  await within(dialog).findByText("This invoice changed. Reload and try again.");

  headerData = { ...HEADER, row_version: 8 };
  await userEvent.click(within(dialog).getByRole("button", { name: "Reload" }));
  await waitFor(() => expect(screen.queryByText(/This invoice changed/)).toBeNull());
  await userEvent.click(within(dialog).getByRole("button", { name: "Void invoice" }));

  await waitFor(() => expect(commands()).toHaveLength(2));
  expect(commands()[1]!.body?.payload).toMatchObject({ expected_version: 8 });
  expect(await screen.findByRole("status")).toHaveTextContent("is voided");
});

it("shows a server 4xx as an inline error", async () => {
  overrides["commands/commercial.document.void"] = () =>
    json({ error: { code: "APPROVAL_REQUIRED", reason: "needs approval" } }, 422);
  const dialog = await openChangeDialog();
  await userEvent.type(within(dialog).getByLabelText(/Reason/), "Mistake");
  await userEvent.click(within(dialog).getByRole("button", { name: "Void invoice" }));
  expect(await within(dialog).findByRole("alert")).toHaveTextContent(
    "This invoice needs an approval first.",
  );
});

// ---------------------------------------------------------------------------
// B. Review preview
// ---------------------------------------------------------------------------

const draftHeader = () => ({
  ...HEADER,
  status: "DRAFT",
  document_number: null,
  net_total: "0.0000",
  tax_total: "0.0000",
  gross_total: "0.0000",
});

it("shows the server's net, tax by component and total on the review page", async () => {
  headerData = draftHeader();
  wrap(<InvoiceReviewPage tenant={TENANT} headerId={HEADER_ID} />);
  expect(await screen.findByRole("status", { name: "Calculating totals" })).toBeInTheDocument();

  const totals = await screen.findByRole("heading", { name: "Totals when you issue" });
  const section = totals.closest("section")!;
  await within(section).findByText("Total due");
  expect(within(section).getByText("Net").parentElement).toHaveTextContent("$100.00");
  expect(within(section).getByText("Tax").parentElement).toHaveTextContent("$20.00");
  expect(within(section).getByText(/VAT 20%, Design work/).parentElement).toHaveTextContent(
    "$20.00",
  );
  expect(within(section).getByText("Total due").parentElement).toHaveTextContent("$120.00");
  expect(screen.queryByText(/computed when the invoice is issued/i)).toBeNull();
  const preview = seen.find((s) => s.path.endsWith("/commercial/preview_totals"));
  expect(preview).toBeDefined();
  expect(screen.getByRole("button", { name: "Issue invoice" })).toBeEnabled();
});

it("shows an inline error with a retry when the preview fails, and holds back issuing", async () => {
  headerData = draftHeader();
  let fail = true;
  overrides["reads/commercial/preview_totals"] = () =>
    fail ? json({ error: { message: "Calculator unavailable" } }, 500) : ok(PREVIEW);
  wrap(<InvoiceReviewPage tenant={TENANT} headerId={HEADER_ID} />);
  const alert = await screen.findByRole("alert");
  expect(alert).toHaveTextContent("Couldn’t calculate the totals.");
  expect(screen.getByRole("button", { name: "Issue invoice" })).toBeDisabled();

  fail = false;
  await userEvent.click(within(alert).getByRole("button", { name: "Try again" }));
  await screen.findByText("Total due");
  expect(screen.getByRole("button", { name: "Issue invoice" })).toBeEnabled();
});

// ---------------------------------------------------------------------------
// D. Receipt reversal
// ---------------------------------------------------------------------------

const openReverseDialog = async () => {
  wrap(<ReceiptRecordedPage tenant={TENANT} settlementId={SETTLEMENT_ID} />);
  await userEvent.click(await screen.findByRole("button", { name: "Reverse this payment" }));
  return screen.findByRole("dialog", { name: "Reverse this payment" });
};

it("reverses a receipt with the payment, book and date, reason optional", async () => {
  const dialog = await openReverseDialog();
  fireEvent.change(within(dialog).getByLabelText(/Accounting date/), {
    target: { value: "2026-11-21" },
  });
  await userEvent.click(within(dialog).getByRole("button", { name: "Reverse payment" }));

  await waitFor(() => expect(commands()).toHaveLength(1));
  const sent = commands()[0]!;
  expect(sent.path).toBe("/api/v2/finance/commands/corrections.payment.reverse");
  expect(sent.bookHeader).toBe(BOOK_ID);
  expect(sent.body?.payload).toEqual({
    payment_id: PAYMENT_ID,
    book_id: BOOK_ID,
    accounting_date: "2026-11-21",
    reason: null,
  });
  expect(await screen.findByRole("status")).toHaveTextContent("Payment RCPT-9 is reversed");
});

it("sends a typed reason", async () => {
  const dialog = await openReverseDialog();
  await userEvent.type(within(dialog).getByLabelText(/Reason/), "Cheque bounced");
  await userEvent.click(within(dialog).getByRole("button", { name: "Reverse payment" }));
  await waitFor(() => expect(commands()).toHaveLength(1));
  expect(commands()[0]!.body?.payload).toMatchObject({ reason: "Cheque bounced" });
});

it("shows a denied reversal and a closed period inline, never as reversed", async () => {
  overrides["commands/corrections.payment.reverse"] = () =>
    receipt("corrections.payment.reverse", "DENIED", {
      error_code: "PERIOD_CLOSED",
      error_reason: "period 2026-11 is closed",
    });
  const dialog = await openReverseDialog();
  await userEvent.click(within(dialog).getByRole("button", { name: "Reverse payment" }));
  expect(await within(dialog).findByRole("alert")).toHaveTextContent(
    "That period is closed. Reopen it in Close, or pick a later date.",
  );
  expect(screen.queryByRole("status")).toBeNull();
});

it("shows a plain denial reason from the server", async () => {
  overrides["commands/corrections.payment.reverse"] = () =>
    receipt("corrections.payment.reverse", "DENIED", {
      error_reason: "payment already reversed",
    });
  const dialog = await openReverseDialog();
  await userEvent.click(within(dialog).getByRole("button", { name: "Reverse payment" }));
  expect(await within(dialog).findByRole("alert")).toHaveTextContent("payment already reversed");
});

it("shows an already reversed receipt without the reverse action", async () => {
  paymentData = { payment_id: PAYMENT_ID, book_id: BOOK_ID, lifecycle: "REVERSED" };
  wrap(<ReceiptRecordedPage tenant={TENANT} settlementId={SETTLEMENT_ID} />);
  expect(await screen.findByText("Payment RCPT-9 reversed")).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Reverse this payment" })).toBeNull();
});
