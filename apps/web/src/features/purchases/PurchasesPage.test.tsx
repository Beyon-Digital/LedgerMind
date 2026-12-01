import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { configureClientEnvironment, resetClientEnvironment } from "@finops/api-client";

import { clearWorkspace, resolveActiveWorkspace } from "../../lib/active-workspace";
import type { PurchaseOrderRow } from "./purchasesApi";
import { PurchasesPage } from "./PurchasesPage";

const TENANT = "purchases-tenant";
const BOOK = "eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee";
const ACME = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
const GLOBEX = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
const PO_A = "11111111-1111-4111-8111-111111111111";
const PO_B = "22222222-2222-4222-8222-222222222222";
const PO_NEW = "33333333-3333-4333-8333-333333333333";

const json = (data: unknown, status = 200) =>
  new Response(JSON.stringify(data), { status, headers: { "content-type": "application/json" } });
const ok = (data: unknown) => json({ ok: true, data });
const page = (items: unknown[], next: string | null = null) => ok({ items, next_cursor: next });

const ORDER_A: PurchaseOrderRow = {
  po_id: PO_A,
  po_ref: "PO-A",
  party_id: ACME,
  vendor_name: "Acme Supplies",
  currency: "EUR",
  committed_total: "239.4568",
  lifecycle: "PARTIALLY_RECEIVED",
  billing_state: "PARTIAL",
  approval_id: null,
  book_id: BOOK,
  line_count: 5,
  lines_received: 2,
  lines_billed: 1,
  row_version: 4,
  created_at: "2026-06-10T10:00:00+00:00",
};
const ORDER_B: PurchaseOrderRow = {
  po_id: PO_B,
  po_ref: null,
  party_id: GLOBEX,
  vendor_name: "Globex",
  currency: "EUR",
  committed_total: "1.0000",
  lifecycle: "DRAFT",
  billing_state: "NONE",
  approval_id: null,
  book_id: BOOK,
  line_count: 1,
  lines_received: 0,
  lines_billed: 0,
  row_version: 1,
  created_at: "2026-06-12T10:00:00+00:00",
};

const vendor = (id: string, name: string) => ({
  party_id: id,
  display_name: name,
  party_kind: "ORGANIZATION",
  status: "ACTIVE",
  external_ref: null,
  roles: ["VENDOR"],
  email: null,
  phone: null,
  tax_id: null,
  row_version: 1,
  sort_key: name.toLowerCase(),
});

const catalogItem = (id: string, label: string, over: Record<string, unknown> = {}) => ({
  catalog_item_id: id,
  sku: label.toUpperCase().slice(0, 3),
  label,
  description: "",
  item_kind: "GOOD",
  uom_code: "EA",
  status: "ACTIVE",
  row_version: 1,
  hsn_sac: null,
  tax_category: null,
  inv_item_id: null,
  stock_name: null,
  prices: [],
  ...over,
});

interface Call {
  path: string;
  url: URL;
  key: string | null;
  payload: Record<string, unknown> | null;
}
let calls: Call[];
let orders: (url: URL) => Response;
let commandReply: () => Response;
let client: QueryClient;

const commandCalls = (op: string) => calls.filter((c) => c.path.endsWith(`/commands/${op}`));
const listCalls = () => calls.filter((c) => c.path.endsWith("/procurement/list_pos"));

const refused = (reason: string) =>
  json({
    receipt: { state: "DENIED", error_code: "FORBIDDEN", error_reason: reason },
    effects: [],
  });
const created = () =>
  json({
    receipt: { state: "SUCCEEDED", result: { po: { po_id: PO_NEW }, deduplicated: false } },
    effects: [],
  });

beforeEach(() => {
  calls = [];
  orders = () => page([ORDER_B, ORDER_A]);
  commandReply = created;
  clearWorkspace();
  resolveActiveWorkspace({
    tenant_mappings: [{ tenant_id: TENANT }],
    active_tenant_context: TENANT,
  });
  window.history.replaceState({}, "", "/app/tools/purchases");
  configureClientEnvironment({
    apiBaseUrl: "http://finance.test",
    getAccessToken: () => "token",
    getTenantId: () => TENANT,
    fetchImpl: vi.fn(async (input: RequestInfo | URL, init: RequestInit = {}) => {
      const url = new URL(String(input));
      const body =
        typeof init.body === "string"
          ? (JSON.parse(init.body) as {
              idempotency_key?: string;
              payload?: Record<string, unknown>;
            })
          : null;
      calls.push({
        path: url.pathname,
        url,
        key: body?.idempotency_key ?? null,
        payload: body?.payload ?? null,
      });
      const path = url.pathname;
      if (path.endsWith("/procurement/list_pos")) return orders(url);
      if (path.endsWith("/commands/procurement.po.create")) return commandReply();
      if (path.includes("/outcomes/")) return json({}, 503);
      if (path.endsWith("/context/active_primary_book")) return ok(BOOK);
      if (path === "/api/v1/preferences") {
        return json({
          base_currency: "EUR",
          country: "DE",
          fiscal_year_start_month: 1,
          business_type: "SERVICES",
          version: 1,
          updated_at: "2026-11-01T00:00:00+00:00",
        });
      }
      if (path.endsWith("/commercial/search_parties")) {
        const q = (url.searchParams.get("q") ?? "").toLowerCase();
        return page(
          [vendor(ACME, "Acme Supplies"), vendor(GLOBEX, "Globex")].filter((v) =>
            v.display_name.toLowerCase().includes(q),
          ),
        );
      }
      if (path.endsWith("/commercial/list_catalog_items")) {
        return page([
          catalogItem("c-stock", "Widget", { inv_item_id: "inv-1", stock_name: "Widget" }),
          catalogItem("c-plain", "Cable"),
        ]);
      }
      if (path.endsWith("/core/search_accounts")) {
        return page([
          {
            id: "acc-1",
            account_number: "6100",
            account_name: "Office supplies",
            account_type: "EXPENSE",
            is_active: true,
          },
        ]);
      }
      if (path.endsWith("/core/books")) return ok({ items: [] });
      if (path.endsWith("/procurement/list_requisitions")) return page([]);
      throw new Error(`Unexpected transport call: ${path}`);
    }) as typeof fetch,
  });
  client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
});

afterEach(() => {
  cleanup();
  client.clear();
  clearWorkspace();
  resetClientEnvironment();
  vi.restoreAllMocks();
});

function mount() {
  return render(
    <QueryClientProvider client={client}>
      <PurchasesPage />
    </QueryClientProvider>,
  );
}

describe("the purchase order list", () => {
  it("shows a loading state, then each order with its vendor, status, progress and total", async () => {
    mount();
    expect(screen.getByRole("status", { name: "Loading orders" })).toBeInTheDocument();
    const list = await screen.findByRole("list", { name: "Purchase orders" });
    const rows = within(list).getAllByRole("listitem");
    expect(rows).toHaveLength(2);
    // Newest first, as the server sends them.
    expect(within(rows[0]!).getByText("Globex")).toBeInTheDocument();
    expect(within(rows[1]!).getByText("Acme Supplies")).toBeInTheDocument();
    const acme = within(rows[1]!);
    expect(acme.getByText(/PO-A · Jun 10, 2026 · 5 lines/)).toBeInTheDocument();
    expect(acme.getByText("Part received")).toBeInTheDocument();
    expect(acme.getByText("2 of 5 lines received")).toBeInTheDocument();
    expect(acme.getByText("Part billed")).toBeInTheDocument();
    expect(acme.getByText("239.4568")).toBeInTheDocument();
    expect(acme.getByText("EUR")).toBeInTheDocument();
    const globex = within(rows[0]!);
    expect(globex.getByText("Draft")).toBeInTheDocument();
    expect(globex.getByText("Nothing received yet")).toBeInTheDocument();
    expect(globex.getByText("Not billed")).toBeInTheDocument();
    expect(globex.getByText(/1 line$/)).toBeInTheDocument();
    // Each row opens the order; no id is shown.
    expect(within(rows[1]!).getByRole("link")).toHaveAttribute(
      "href",
      `/app/tools/purchases/${PO_A}`,
    );
    expect(document.body.textContent).not.toMatch(/11111111|22222222|aaaaaaaa|eeeeeeee/);
    // One primary action in the view.
    expect(screen.getAllByRole("button", { name: "New purchase order" })).toHaveLength(1);
  });

  it("lays a row out in columns by the list's own width, not the viewport's", async () => {
    mount();
    const list = await screen.findByRole("list", { name: "Purchase orders" });
    // The sidebar takes 264px from a tablet, so a viewport breakpoint would
    // squeeze the status badge into a narrow column.
    expect(list.closest(".\\@container")).not.toBeNull();
    const link = within(list).getAllByRole("link")[0]!;
    expect(link.className).toContain("grid-cols-1");
    expect(link.className).toContain("@3xl:grid-cols-12");
    expect(link.className).not.toMatch(/(^|\s)md:/);
  });

  it("says an empty workspace has no orders, with the one action in the empty state", async () => {
    orders = () => page([]);
    mount();
    expect(await screen.findByText("No purchase orders yet.")).toBeInTheDocument();
    expect(screen.getAllByRole("button", { name: "New purchase order" })).toHaveLength(1);
  });

  it("filters by status, sending the status to the server", async () => {
    const user = userEvent.setup();
    mount();
    await screen.findByRole("list", { name: "Purchase orders" });
    await user.click(screen.getByRole("button", { name: /^Filters/ }));
    await user.click(screen.getByRole("combobox", { name: "Status" }));
    await user.click(await screen.findByRole("option", { name: "Waiting for approval" }));
    await waitFor(() =>
      expect(listCalls().at(-1)!.url.searchParams.get("lifecycle")).toBe("SUBMITTED"),
    );
    expect(listCalls()[0]!.url.searchParams.get("lifecycle")).toBeNull();
  });

  it("filters by vendor, picked by name", async () => {
    const user = userEvent.setup();
    mount();
    await screen.findByRole("list", { name: "Purchase orders" });
    await user.click(screen.getByRole("button", { name: /^Filters/ }));
    await user.click(screen.getByRole("combobox", { name: "Vendor" }));
    await user.click(await screen.findByRole("option", { name: /Globex/ }));
    await waitFor(() => expect(listCalls().at(-1)!.url.searchParams.get("party_id")).toBe(GLOBEX));
    expect(
      calls
        .find((c) => c.path.endsWith("/commercial/search_parties"))!
        .url.searchParams.get("role"),
    ).toBe("VENDOR");
  });

  it("explains a filter that matches nothing and offers to clear it", async () => {
    const user = userEvent.setup();
    orders = (url) => (url.searchParams.get("lifecycle") ? page([]) : page([ORDER_A]));
    mount();
    await screen.findByRole("list", { name: "Purchase orders" });
    await user.click(screen.getByRole("button", { name: /^Filters/ }));
    await user.click(screen.getByRole("combobox", { name: "Status" }));
    await user.click(await screen.findByRole("option", { name: "Closed" }));
    expect(await screen.findByText("No orders match these filters.")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Clear filters" }));
    expect(await screen.findByRole("list", { name: "Purchase orders" })).toBeInTheDocument();
  });

  it("shows an inline error with a way to try again", async () => {
    let fail = true;
    orders = () =>
      fail ? json({ error: { message: "Purchasing is unavailable." } }, 500) : page([ORDER_A]);
    const user = userEvent.setup();
    mount();
    const alert = await screen.findByRole("alert");
    fail = false;
    await user.click(within(alert).getByRole("button", { name: "Try again" }));
    expect(await screen.findByText("Acme Supplies")).toBeInTheDocument();
  });

  it("loads more orders when the server has them", async () => {
    orders = (url) =>
      url.searchParams.get("cursor") ? page([ORDER_A]) : page([ORDER_B], "next-page");
    const user = userEvent.setup();
    mount();
    await screen.findByText("Globex");
    expect(screen.queryByText("Acme Supplies")).toBeNull();
    await user.click(screen.getByRole("button", { name: "Show more orders" }));
    expect(await screen.findByText("Acme Supplies")).toBeInTheDocument();
    expect(screen.getByText("Globex")).toBeInTheDocument();
    expect(listCalls().at(-1)!.url.searchParams.get("cursor")).toBe("next-page");
    expect(screen.queryByRole("button", { name: "Show more orders" })).toBeNull();
  });
});

describe("the Requests tab", () => {
  it("holds the purchase requests, with its own one primary action", async () => {
    const user = userEvent.setup();
    mount();
    await screen.findByRole("list", { name: "Purchase orders" });
    await user.click(screen.getByRole("tab", { name: "Requests" }));
    expect(await screen.findByText("No requisitions")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "New request" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "New purchase order" })).toBeNull();
    await user.click(screen.getByRole("tab", { name: "Orders" }));
    expect(await screen.findByRole("list", { name: "Purchase orders" })).toBeInTheDocument();
  });
});

describe("creating a purchase order", () => {
  async function open(user: ReturnType<typeof userEvent.setup>) {
    mount();
    await screen.findByRole("list", { name: "Purchase orders" });
    await user.click(screen.getByRole("button", { name: "New purchase order" }));
    const dialog = await screen.findByRole("dialog");
    await waitFor(() =>
      expect(within(dialog).getByRole("button", { name: "Create order" })).toBeEnabled(),
    );
    return dialog;
  }

  async function pickVendor(dialog: HTMLElement, user: ReturnType<typeof userEvent.setup>) {
    await user.click(within(dialog).getByRole("combobox", { name: /^Vendor/ }));
    await user.click(await screen.findByRole("option", { name: /Acme Supplies/ }));
  }

  async function pickAccount(dialog: HTMLElement, user: ReturnType<typeof userEvent.setup>) {
    await user.click(within(dialog).getByRole("combobox", { name: /^Account/ }));
    await user.click(await screen.findByRole("option", { name: /Office supplies/ }));
  }

  it("checks the form before sending and asks for an account on a line that is not in stock", async () => {
    const user = userEvent.setup();
    const dialog = await open(user);
    expect(within(dialog).getByRole("combobox", { name: /^Currency/ })).toHaveTextContent("EUR");
    await user.click(within(dialog).getByRole("button", { name: "Create order" }));
    expect(await within(dialog).findByText("Choose a vendor.")).toBeInTheDocument();
    expect(within(dialog).getByText("Describe what you are ordering.")).toBeInTheDocument();
    expect(within(dialog).getByText("Enter a unit price.")).toBeInTheDocument();
    expect(
      within(dialog).getByText("Choose the account this cost belongs to."),
    ).toBeInTheDocument();
    expect(commandCalls("procurement.po.create")).toHaveLength(0);
  });

  it("shows the exact total as the lines are typed", async () => {
    const user = userEvent.setup();
    const dialog = await open(user);
    const line = within(within(dialog).getByRole("group", { name: "Line 1" }));
    await user.clear(line.getByLabelText(/^Quantity/));
    await user.type(line.getByLabelText(/^Quantity/), "1.5");
    await user.type(line.getByLabelText(/^Unit price/), "0.0001");
    // The line's own total and the order total.
    expect(within(dialog).getAllByText("0.0002")).toHaveLength(2);
    await user.click(within(dialog).getByRole("button", { name: "Add line" }));
    const second = within(within(dialog).getByRole("group", { name: "Line 2" }));
    await user.clear(second.getByLabelText(/^Quantity/));
    await user.type(second.getByLabelText(/^Quantity/), "10");
    await user.type(second.getByLabelText(/^Unit price/), "2.50");
    expect(within(dialog).getByText("25.0002")).toBeInTheDocument();
    await user.click(within(dialog).getByRole("button", { name: "Remove line 1" }));
    expect(within(dialog).getAllByText("25.0000")).toHaveLength(2);
  });

  it("creates the order with the typed values and opens its page", async () => {
    const user = userEvent.setup();
    const dialog = await open(user);
    await pickVendor(dialog, user);
    await user.type(within(dialog).getByLabelText(/^Your reference/), "PO-2026-7");
    const line = within(within(dialog).getByRole("group", { name: "Line 1" }));
    await user.type(line.getByLabelText(/^Description/), "Printer paper");
    await user.clear(line.getByLabelText(/^Quantity/));
    await user.type(line.getByLabelText(/^Quantity/), "12.5");
    await user.type(line.getByLabelText(/^Unit$/), "BOX");
    await user.type(line.getByLabelText(/^Unit price/), "3.20");
    await user.type(line.getByLabelText(/^Over-receipt tolerance/), "5");
    await pickAccount(dialog, user);
    await user.click(within(dialog).getByRole("button", { name: "Create order" }));

    await waitFor(() => expect(window.location.pathname).toBe(`/app/tools/purchases/${PO_NEW}`));
    const sent = commandCalls("procurement.po.create");
    expect(sent).toHaveLength(1);
    expect(sent[0]!.payload).toEqual({
      book_id: BOOK,
      party_id: ACME,
      budget_id: null,
      currency: "EUR",
      po_ref: "PO-2026-7",
      lines: [
        {
          requisition_line_id: null,
          dimension_set_id: null,
          line_kind: "GOODS",
          description: "Printer paper",
          catalog_item_id: null,
          uom_code: "BOX",
          ordered_qty: "12.5",
          unit_price: "3.20",
          over_tolerance_pct: "5",
          account_id: "acc-1",
        },
      ],
    });
    expect(sent[0]!.key).toMatch(/^po-create-/);
  });

  it("needs no account for an item tracked in stock and sends no account", async () => {
    const user = userEvent.setup();
    const dialog = await open(user);
    await pickVendor(dialog, user);
    const line = within(within(dialog).getByRole("group", { name: "Line 1" }));
    await user.click(line.getByRole("combobox", { name: /^Item/ }));
    await user.click(await screen.findByRole("option", { name: /Widget/ }));
    expect(line.getByLabelText(/^Description/)).toHaveValue("Widget");
    expect(line.getByLabelText(/^Unit$/)).toHaveValue("EA");
    expect(line.queryByRole("combobox", { name: /^Account/ })).toBeNull();
    expect(line.getByText(/Tracked in stock/)).toBeInTheDocument();
    await user.type(line.getByLabelText(/^Unit price/), "9");
    await user.click(within(dialog).getByRole("button", { name: "Create order" }));
    await waitFor(() => expect(commandCalls("procurement.po.create")).toHaveLength(1));
    const lines = commandCalls("procurement.po.create")[0]!.payload!.lines as Array<
      Record<string, unknown>
    >;
    expect(lines[0]).toMatchObject({
      catalog_item_id: "c-stock",
      account_id: null,
      line_kind: "GOODS",
      uom_code: "EA",
    });
  });

  it("says a refusal in words, with a fresh key for the next try", async () => {
    commandReply = () => refused("command:party_not_vendor");
    const user = userEvent.setup();
    const dialog = await open(user);
    await pickVendor(dialog, user);
    const line = within(within(dialog).getByRole("group", { name: "Line 1" }));
    await user.type(line.getByLabelText(/^Description/), "Printer paper");
    await user.type(line.getByLabelText(/^Unit price/), "3");
    await pickAccount(dialog, user);
    await user.click(within(dialog).getByRole("button", { name: "Create order" }));
    expect(await within(dialog).findByText(/not set up as a vendor/)).toBeInTheDocument();
    expect(document.body.textContent).not.toMatch(/party_not_vendor/);
    await user.click(within(dialog).getByRole("button", { name: "Create order" }));
    await waitFor(() => expect(commandCalls("procurement.po.create")).toHaveLength(2));
    const keys = commandCalls("procurement.po.create").map((c) => c.key);
    expect(new Set(keys).size).toBe(2);
    expect(window.location.pathname).toBe("/app/tools/purchases");
  });

  it("keeps the key and locks the form when the outcome is not known, so a second try records it once", async () => {
    commandReply = () => json({}, 503);
    const user = userEvent.setup();
    const dialog = await open(user);
    await pickVendor(dialog, user);
    const line = within(within(dialog).getByRole("group", { name: "Line 1" }));
    await user.type(line.getByLabelText(/^Description/), "Printer paper");
    await user.type(line.getByLabelText(/^Unit price/), "3");
    await pickAccount(dialog, user);
    await user.click(within(dialog).getByRole("button", { name: "Create order" }));
    expect(
      await within(dialog).findByText(/could not confirm whether this was recorded/),
    ).toBeInTheDocument();
    expect(within(dialog).queryByText(/Nothing was recorded/)).toBeNull();
    expect(line.getByLabelText(/^Description/)).toBeDisabled();

    commandReply = created;
    await user.click(within(dialog).getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(window.location.pathname).toBe(`/app/tools/purchases/${PO_NEW}`));
    const keys = commandCalls("procurement.po.create").map((c) => c.key);
    expect(new Set(keys).size).toBe(1);
  });
});
