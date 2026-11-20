import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { configureClientEnvironment, resetClientEnvironment } from "@finops/api-client";

import { clearWorkspace, resolveActiveWorkspace } from "../../lib/active-workspace";
import type { PoLineRow, PurchaseOrderRow } from "../purchases/purchasesApi";
import { BillNewPage } from "./BillNewPage";

const TENANT = "bill-from-order-tenant";
const BOOK = "book-1";
const PO = "11111111-1111-4111-8111-111111111111";
const ACME = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";

const json = (data: unknown, status = 200) =>
  new Response(JSON.stringify(data), { status, headers: { "content-type": "application/json" } });
const ok = (data: unknown) => json({ ok: true, data });
const page = (items: unknown[]) => ok({ items, next_cursor: null });
const receipt = (state: string, extra: Record<string, unknown> = {}) =>
  json({ receipt: { state, ...extra }, effects: [] });

const order = (over: Partial<PurchaseOrderRow> = {}): PurchaseOrderRow => ({
  po_id: PO,
  po_ref: "PO-A",
  party_id: ACME,
  vendor_name: "Acme Supplies",
  currency: "EUR",
  committed_total: "100.0000",
  lifecycle: "PARTIALLY_RECEIVED",
  billing_state: "NONE",
  approval_id: null,
  book_id: BOOK,
  line_count: 2,
  lines_received: 1,
  lines_billed: 0,
  row_version: 3,
  created_at: "2026-06-10T10:00:00+00:00",
  ...over,
});

const line = (over: Partial<PoLineRow> = {}): PoLineRow => ({
  po_line_id: "l-widgets",
  seq: 1,
  line_kind: "GOODS",
  description: "Widgets",
  catalog_item_id: "cat-widget",
  item_sku: "WID",
  item_name: "Widget",
  stock_linked: true,
  stock_item_id: "item-1",
  uom_code: "EA",
  ordered_qty: "10",
  unit_price: "12.5",
  extended_amount: "125.0000",
  received_qty: "10",
  returned_qty: "0",
  net_received: "10",
  outstanding: "0",
  billed_qty: "4",
  billed_value: "50.0000",
  cancelled_qty: "0",
  over_tolerance_pct: "0",
  grni_qty: "10",
  account_id: null,
  account_number: null,
  account_name: null,
  ...over,
});

const DEFAULTS = (grni: boolean) => ({
  book_id: BOOK,
  accounts: {
    inventory: null,
    cogs: null,
    stock_adjustment: null,
    grni: grni
      ? {
          account_id: "acct-2999",
          account_number: "2999",
          account_name: "Goods received not invoiced",
        }
      : null,
  },
  costing_policy: null,
});

interface Call {
  path: string;
  url: URL;
  body: { idempotency_key?: string; payload?: Record<string, unknown> } | null;
}
let calls: Call[];
let orders: PurchaseOrderRow[];
let lines: PoLineRow[];
let ordersReply: ((url: URL) => Response) | null;
let grniMapped: boolean;
let client: QueryClient;

const commands = (op: string) => calls.filter((c) => c.path.endsWith(`/commands/${op}`));

beforeEach(() => {
  calls = [];
  orders = [order()];
  lines = [
    line(),
    line({
      po_line_id: "l-cable",
      seq: 2,
      description: "Cable",
      catalog_item_id: null,
      stock_linked: false,
      stock_item_id: null,
      uom_code: "M",
      ordered_qty: "5.5",
      unit_price: "3.25",
      net_received: "5.5",
      billed_qty: "0",
      grni_qty: "0",
    }),
    line({
      po_line_id: "l-done",
      seq: 3,
      description: "Already billed",
      net_received: "3",
      billed_qty: "3",
    }),
  ];
  ordersReply = null;
  grniMapped = true;
  clearWorkspace();
  resolveActiveWorkspace({
    tenant_mappings: [{ tenant_id: TENANT }],
    active_tenant_context: TENANT,
  });
  window.history.replaceState({}, "", `/app/money/bills/new?po=${PO}`);
  configureClientEnvironment({
    apiBaseUrl: "http://finance.test",
    getAccessToken: () => "test",
    getTenantId: () => TENANT,
    fetchImpl: vi.fn(async (input: RequestInfo | URL, init: RequestInit = {}) => {
      const url = new URL(String(input));
      const path = url.pathname;
      const body = typeof init.body === "string" ? JSON.parse(init.body) : null;
      calls.push({ path, url, body });
      if (path.endsWith("/context/active_primary_book")) return ok(BOOK);
      if (path === "/api/v1/preferences")
        return json({
          base_currency: "INR",
          country: "IN",
          fiscal_year_start_month: 4,
          business_type: "SERVICES",
          version: 1,
          updated_at: "2026-11-01T00:00:00+00:00",
        });
      if (path.endsWith("/procurement/list_pos")) {
        if (ordersReply) return ordersReply(url);
        const wanted = url.searchParams.get("po_id");
        const lifecycle = url.searchParams.get("lifecycle");
        return page(
          orders.filter(
            (o) => (!wanted || o.po_id === wanted) && (!lifecycle || o.lifecycle === lifecycle),
          ),
        );
      }
      if (path.endsWith("/procurement/list_po_lines")) return page(lines);
      if (path.endsWith("/inventory/stock_defaults")) return ok(DEFAULTS(grniMapped));
      if (path.endsWith("/commercial/search_parties")) return page([]);
      if (path.endsWith("/core/search_accounts")) return page([]);
      if (path.endsWith("/commercial/list_beneficiaries")) return page([]);
      if (path.endsWith("/commands/commercial.document.draft")) {
        return receipt("SUCCEEDED", { result: { header_id: "hdr-1" } });
      }
      if (path.endsWith("/commands/payables.bill.register")) {
        return receipt("SUCCEEDED", {
          result: {
            bill: { bill_id: "bill-1", duplicate_state: "NONE" },
            created: true,
            duplicate_conflict: false,
          },
        });
      }
      if (path.includes("/outcomes/")) return json({ found: false });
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
  window.history.replaceState({}, "", "/");
});

function mount() {
  return render(
    <QueryClientProvider client={client}>
      <BillNewPage />
    </QueryClientProvider>,
  );
}

const lineBlock = (n: number) => within(screen.getByRole("group", { name: `Line ${n}` }));

describe("bill from a purchase order, opened from the order", () => {
  it("fills the bill from what was received and not billed, at the order's price", async () => {
    mount();
    await waitFor(() => expect(lineBlock(1).getByLabelText(/Description/)).toHaveValue("Widgets"));
    expect(lineBlock(1).getByLabelText(/Quantity/)).toHaveValue("6");
    expect(lineBlock(1).getByLabelText(/Unit price/)).toHaveValue("12.5");
    expect(lineBlock(2).getByLabelText(/Description/)).toHaveValue("Cable");
    expect(lineBlock(2).getByLabelText(/Quantity/)).toHaveValue("5.5");
    expect(lineBlock(2).getByLabelText(/Unit price/)).toHaveValue("3.25");
    // The line billed in full is left out.
    expect(screen.queryByRole("group", { name: "Line 3" })).toBeNull();
    expect(screen.getByRole("combobox", { name: /Vendor/ })).toHaveTextContent("Acme Supplies");
    expect(screen.getByRole("combobox", { name: /Currency/ })).toHaveTextContent("EUR");
    // Goods booked to goods received not invoiced post there; the other line has
    // no account, and the page says so.
    expect(lineBlock(1).getByRole("combobox", { name: /Expense account/ })).toHaveTextContent(
      "2999 Goods received not invoiced",
    );
    expect(lineBlock(2).getByRole("combobox", { name: /Expense account/ })).toHaveTextContent(
      "Choose an account",
    );
    expect(
      screen.getByText(/Filled in from order PO-A: what was received and not yet billed/),
    ).toBeInTheDocument();
    expect(
      screen.getByText(/were not booked to goods received not invoiced have no account/),
    ).toBeInTheDocument();
  });

  it("saves the draft with each order line's reference, item, unit and account", async () => {
    const user = userEvent.setup();
    mount();
    await waitFor(() => expect(lineBlock(1).getByLabelText(/Description/)).toHaveValue("Widgets"));
    await user.type(screen.getByLabelText(/Vendor invoice number/), "INV-77");
    await user.type(screen.getByLabelText(/Invoice date/), "2026-06-20");
    await user.click(screen.getByRole("button", { name: "Save bill" }));
    await waitFor(() => expect(commands("commercial.document.draft")).toHaveLength(1));
    const payload = commands("commercial.document.draft")[0]?.body?.payload as {
      party_id: string;
      currency: string;
      lines: Record<string, unknown>[];
    };
    expect(payload.party_id).toBe(ACME);
    expect(payload.currency).toBe("EUR");
    expect(payload.lines).toMatchObject([
      {
        catalog_item_id: "cat-widget",
        description: "Widgets",
        quantity: "6",
        unit_price: "12.5",
        uom_code: "EA",
        account_id: "acct-2999",
        source_line_ref: "po-line:l-widgets",
      },
      {
        catalog_item_id: null,
        description: "Cable",
        quantity: "5.5",
        unit_price: "3.25",
        uom_code: "M",
        account_id: null,
        source_line_ref: "po-line:l-cable",
      },
    ]);
  });

  it("does not invent an account when the workspace has none for goods received not invoiced", async () => {
    grniMapped = false;
    mount();
    await waitFor(() => expect(lineBlock(1).getByLabelText(/Description/)).toHaveValue("Widgets"));
    expect(lineBlock(1).getByRole("combobox", { name: /Expense account/ })).toHaveTextContent(
      "Choose an account",
    );
    expect(
      screen.getByText(
        /No goods received not invoiced account is set, so choose an account on each line/,
      ),
    ).toBeInTheDocument();
  });

  it("says when everything received has been billed and leaves the form as it was", async () => {
    lines = [line({ billed_qty: "10" })];
    mount();
    expect(
      await screen.findByText("Everything received on order PO-A has already been billed."),
    ).toBeInTheDocument();
    expect(lineBlock(1).getByLabelText(/Description/)).toHaveValue("");
  });

  it("reports an order that cannot be read and fills the form on a retry", async () => {
    let fail = true;
    ordersReply = (url) =>
      fail
        ? json({ error: { message: "Purchasing is unavailable." } }, 500)
        : page(orders.filter((o) => o.po_id === url.searchParams.get("po_id")));
    const user = userEvent.setup();
    mount();
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Couldn't fill in the bill from the order.");
    fail = false;
    await user.click(within(alert).getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(lineBlock(1).getByLabelText(/Description/)).toHaveValue("Widgets"));
  });

  it("reports an order that does not exist", async () => {
    orders = [];
    mount();
    expect(await screen.findByRole("alert")).toHaveTextContent(/That order could not be found/);
  });
});

describe("Bill from purchase order, chosen on the form", () => {
  beforeEach(() => {
    window.history.replaceState({}, "", "/app/money/bills/new");
  });

  it("offers orders with goods received across vendors and fills the form from the one chosen", async () => {
    orders = [
      order(),
      order({
        po_id: "22222222-2222-4222-8222-222222222222",
        po_ref: "PO-B",
        vendor_name: "Globex",
        lifecycle: "RECEIVED",
        created_at: "2026-06-12T10:00:00+00:00",
      }),
      order({ po_id: "33333333-3333-4333-8333-333333333333", po_ref: "PO-C", lifecycle: "DRAFT" }),
    ];
    const user = userEvent.setup();
    mount();
    expect(lineBlock(1).getByLabelText(/Description/)).toHaveValue("");
    await user.click(screen.getByRole("button", { name: "Bill from purchase order" }));
    const dialog = within(await screen.findByRole("dialog"));
    await user.click(await dialog.findByRole("combobox", { name: /Purchase order/ }));
    const options = (await screen.findAllByRole("option")).map((o) => o.textContent);
    // Newest first, and a draft order is not offered.
    expect(options).toEqual([
      expect.stringContaining("PO-B · Globex"),
      expect.stringContaining("PO-A · Acme Supplies"),
    ]);
    await user.click(screen.getByRole("option", { name: /PO-A · Acme Supplies/ }));
    await user.click(dialog.getByRole("button", { name: "Use this order" }));
    await waitFor(() => expect(lineBlock(1).getByLabelText(/Description/)).toHaveValue("Widgets"));
    expect(screen.getByRole("combobox", { name: /Vendor/ })).toHaveTextContent("Acme Supplies");
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("asks for an order before it will fill anything in", async () => {
    const user = userEvent.setup();
    mount();
    await user.click(screen.getByRole("button", { name: "Bill from purchase order" }));
    const dialog = within(await screen.findByRole("dialog"));
    await dialog.findByRole("combobox", { name: /Purchase order/ });
    await user.click(dialog.getByRole("button", { name: "Use this order" }));
    expect(await dialog.findByText("Choose an order.")).toBeInTheDocument();
  });

  it("says so when no order has goods received", async () => {
    orders = [order({ lifecycle: "APPROVED" })];
    const user = userEvent.setup();
    mount();
    await user.click(screen.getByRole("button", { name: "Bill from purchase order" }));
    expect(
      await screen.findByText(
        "No order has goods received yet. Receive goods against an order first.",
      ),
    ).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Use this order" })).toBeDisabled();
  });

  it("warns that the lines already entered are replaced", async () => {
    const user = userEvent.setup();
    mount();
    await user.type(lineBlock(1).getByLabelText(/Description/), "Something typed");
    await user.click(screen.getByRole("button", { name: "Bill from purchase order" }));
    expect(
      await screen.findByText(/The lines you entered are replaced by what was received/),
    ).toBeInTheDocument();
  });
});
