import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { configureClientEnvironment, resetClientEnvironment } from "@finops/api-client";

import type { CatalogItem } from "../suite/api";
import { draftManualBill } from "../money-out/billEntry";
import { ItemsPage } from "./ItemsPage";

const json = (data: unknown, status = 200) =>
  new Response(JSON.stringify(data), { status, headers: { "content-type": "application/json" } });

const WIDGET: CatalogItem = {
  catalog_item_id: "item-1",
  sku: "WID-1",
  label: "Widget",
  description: "A widget",
  item_kind: "GOOD",
  uom_code: "EA",
  status: "ACTIVE",
  row_version: 3,
  hsn_sac: "8471",
  tax_category: "goods",
  inv_item_id: null,
  stock_name: null,
  prices: [{ currency: "INR", unit_price: "1500.0000" }],
};

interface Sent {
  op: string;
  payload: Record<string, unknown>;
}
let sent: Sent[];
let country: string;

beforeEach(() => {
  sent = [];
  country = "IN";
  configureClientEnvironment({
    apiBaseUrl: "http://finance.test",
    getAccessToken: () => "token",
    getTenantId: () => "tenant-1",
    fetchImpl: vi.fn(async (input: RequestInfo | URL, init: RequestInit = {}) => {
      const url = new URL(String(input));
      if (url.pathname === "/api/v1/preferences")
        return json({
          base_currency: "INR",
          country,
          fiscal_year_start_month: 4,
          business_type: "SERVICES",
          version: 1,
          updated_at: "2026-11-01T00:00:00+00:00",
        });
      if (url.pathname.includes("/commands/")) {
        const op = url.pathname.split("/commands/")[1] ?? "";
        const body = JSON.parse(String(init.body ?? "{}")) as { payload: Record<string, unknown> };
        sent.push({ op, payload: body.payload });
        return json({
          receipt: { state: "SUCCEEDED", result: { catalog_item_id: "item-1", row_version: 4 } },
          effects: [],
        });
      }
      if (url.pathname.endsWith("/list_catalog_items"))
        return json({ ok: true, data: { items: [WIDGET], next_cursor: null } });
      if (url.pathname.endsWith("/list_items"))
        return json({
          ok: true,
          data: {
            items: [
              {
                item_id: "stock-1",
                sku: "WID-1",
                name: "Widget (stock)",
                base_uom: "EA",
                lifecycle: "ACTIVE",
                qty_on_hand: "0",
                qty_reserved: "0",
                stock_value: "0.0000",
              },
            ],
            next_cursor: null,
          },
        });
      throw new Error(`Unexpected call: ${url.pathname}`);
    }) as typeof fetch,
  });
});
afterEach(() => {
  cleanup();
  resetClientEnvironment();
  vi.restoreAllMocks();
});

function mount() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  return render(
    <QueryClientProvider client={client}>
      <ItemsPage />
    </QueryClientProvider>,
  );
}

describe("ItemsPage", () => {
  it("lists items with HSN, category and price context", async () => {
    mount();
    expect(await screen.findByText("Widget")).toBeTruthy();
    expect(screen.getByText("WID-1 · HSN 8471 · goods")).toBeTruthy();
  });

  it("opens the folded details when one of them needs fixing", async () => {
    const user = userEvent.setup();
    mount();
    await user.click(
      (await screen.findAllByRole("button", { name: "New item" }))[0] as HTMLElement,
    );
    const dialog = await screen.findByRole("dialog");
    await user.type(within(dialog).getByLabelText(/^Code/), "SVC-9");
    await user.type(within(dialog).getByLabelText(/^Name/), "Consulting");
    await user.click(within(dialog).getByRole("button", { name: "More details" }));
    await user.type(within(dialog).getByLabelText(/HSN code/), "99831");
    await user.click(within(dialog).getByRole("button", { name: "More details" }));
    expect(within(dialog).queryByLabelText(/HSN code/)).toBeNull();
    await user.click(within(dialog).getByRole("button", { name: "Create item" }));
    expect(await within(dialog).findByText("Use 4, 6 or 8 digits.")).toBeTruthy();
    expect(within(dialog).getByLabelText(/HSN code/)).toHaveProperty("value", "99831");
    expect(sent).toHaveLength(0);
  });

  it("creates an item, and refuses a malformed HSN before sending anything", async () => {
    const user = userEvent.setup();
    mount();
    await user.click(
      (await screen.findAllByRole("button", { name: "New item" }))[0] as HTMLElement,
    );
    const dialog = await screen.findByRole("dialog");
    await user.type(within(dialog).getByLabelText(/^Code/), "SVC-9");
    await user.type(within(dialog).getByLabelText(/^Name/), "Consulting");
    // The tax details and unit are one tap away, not in the way.
    expect(within(dialog).queryByLabelText(/HSN code/)).toBeNull();
    await user.click(within(dialog).getByRole("button", { name: "More details" }));
    await user.type(within(dialog).getByLabelText(/HSN code/), "99831");
    await user.click(within(dialog).getByRole("button", { name: "Create item" }));
    expect(await within(dialog).findByText("Use 4, 6 or 8 digits.")).toBeTruthy();
    expect(sent).toHaveLength(0);
    const hsn = within(dialog).getByLabelText(/HSN code/);
    await user.clear(hsn);
    await user.type(hsn, "998314");
    await user.type(within(dialog).getByLabelText(/Tax category/), "services");
    await user.type(within(dialog).getByLabelText(/Default price/), "2500.50");
    await user.click(within(dialog).getByRole("button", { name: "Create item" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]?.op).toBe("commercial.catalog.upsert");
    expect(sent[0]?.payload).toMatchObject({
      sku: "SVC-9",
      label: "Consulting",
      item_kind: "GOOD",
      hsn_sac: "998314",
      tax_category: "services",
      price: { price_list: "BASE", currency: "INR", unit_price: "2500.50" },
    });
  });

  const categoryOptions = (dialog: HTMLElement) =>
    Array.from(dialog.querySelectorAll("#tax-category-options option")).map((o) =>
      o.getAttribute("value"),
    );

  it("suggests the India GST slabs first in an India workspace", async () => {
    const user = userEvent.setup();
    mount();
    await user.click(
      (await screen.findAllByRole("button", { name: "New item" }))[0] as HTMLElement,
    );
    const dialog = await screen.findByRole("dialog");
    await user.click(within(dialog).getByRole("button", { name: "More details" }));
    await waitFor(() =>
      expect(categoryOptions(dialog).slice(0, 4)).toEqual(["gst-0", "gst-5", "gst-18", "gst-40"]),
    );
    expect(categoryOptions(dialog)).toContain("services");
  });

  it("keeps the starter categories in any other workspace", async () => {
    country = "US";
    const user = userEvent.setup();
    mount();
    await user.click(
      (await screen.findAllByRole("button", { name: "New item" }))[0] as HTMLElement,
    );
    const dialog = await screen.findByRole("dialog");
    await user.click(within(dialog).getByRole("button", { name: "More details" }));
    await waitFor(() => expect(categoryOptions(dialog)).toContain("services"));
    expect(categoryOptions(dialog).some((c) => c?.startsWith("gst-"))).toBe(false);
  });

  it("links a stock item after saving, using the version the save returned", async () => {
    const user = userEvent.setup();
    mount();
    await user.click(await screen.findByRole("button", { name: "Edit Widget" }));
    const dialog = await screen.findByRole("dialog");
    await user.click(within(dialog).getByRole("combobox", { name: "Stock item" }));
    await user.click(await screen.findByRole("option", { name: /Widget \(stock\)/ }));
    await user.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(sent).toHaveLength(2));
    expect(sent[0]?.op).toBe("commercial.catalog.upsert");
    expect(sent[1]?.op).toBe("commercial.catalog.link_stock");
    expect(sent[1]?.payload).toEqual({
      catalog_item_id: "item-1",
      inv_item_id: "stock-1",
      expected_version: 4,
    });
  });
});

describe("bill lines keep their item", () => {
  it("sends the catalog item and unit of a picked line", async () => {
    const calls: Array<Record<string, unknown>> = [];
    configureClientEnvironment({
      apiBaseUrl: "http://finance.test",
      getAccessToken: () => "token",
      getTenantId: () => "tenant-1",
      fetchImpl: vi.fn(async (_input: RequestInfo | URL, init: RequestInit = {}) => {
        calls.push(JSON.parse(String(init.body ?? "{}")) as Record<string, unknown>);
        return json({ receipt: { state: "SUCCEEDED", result: {} }, effects: [] });
      }) as typeof fetch,
    });
    await draftManualBill(
      {
        vendor: { id: "v1", label: "Vendor" },
        vendorReference: "INV-1",
        invoiceDate: "2026-11-19",
        dueDate: "",
        currency: "INR",
        memo: "",
        lines: [
          {
            rowId: 0,
            description: "Widget",
            quantity: "2",
            unitPrice: "1500",
            account: null,
            catalogItem: { id: "item-1", label: "Widget", item: WIDGET },
          },
          { rowId: 1, description: "Freight", quantity: "1", unitPrice: "100", account: null },
        ],
      } as never,
      "book-1",
      "key-1",
    );
    const lines = (calls[0]?.payload as { lines: Array<Record<string, unknown>> }).lines;
    expect(lines[0]).toMatchObject({ catalog_item_id: "item-1", uom_code: "EA" });
    expect(lines[1]).toMatchObject({ catalog_item_id: null, uom_code: null });
  });
});
