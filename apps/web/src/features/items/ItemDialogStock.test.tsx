import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { configureClientEnvironment, resetClientEnvironment } from "@finops/api-client";

import type { StockDefaults } from "../inventory/stockApi";
import type { CatalogItem } from "../suite/api";
import { ItemDialog } from "./ItemDialog";

const json = (data: unknown, status = 200) =>
  new Response(JSON.stringify(data), { status, headers: { "content-type": "application/json" } });
const ok = (data: unknown) => json({ ok: true, data });

const BOOK = "eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee";
const INVENTORY = "a1a1a1a1-a1a1-4a1a-8a1a-a1a1a1a1a1a1";
const COGS = "b2b2b2b2-b2b2-4b2b-8b2b-b2b2b2b2b2b2";
const ADJUST = "c3c3c3c3-c3c3-4c3c-8c3c-c3c3c3c3c3c3";
const STOCK_ITEM = "d4d4d4d4-d4d4-4d4d-8d4d-d4d4d4d4d4d4";
const CATALOG_ITEM = "99999999-9999-4999-8999-999999999999";

const account = (id: string, number: string, name: string) => ({
  account_id: id,
  account_number: number,
  account_name: name,
});

const FULL: StockDefaults = {
  book_id: BOOK,
  accounts: {
    inventory: account(INVENTORY, "1300", "Inventory"),
    cogs: account(COGS, "5100", "Cost of goods sold"),
    stock_adjustment: account(ADJUST, "5999", "Stock adjustments"),
    grni: null,
  },
  costing_policy: {
    policy_id: "55555555-5555-4555-8555-555555555555",
    method: "WEIGHTED_AVERAGE",
    version: 1,
    effective_from: "2026-01-01",
  },
};

const SERVICE_ITEM: CatalogItem = {
  catalog_item_id: "item-svc",
  sku: "SVC-1",
  label: "Consulting",
  description: "",
  item_kind: "SERVICE",
  uom_code: null,
  status: "ACTIVE",
  row_version: 1,
  hsn_sac: null,
  tax_category: null,
  inv_item_id: null,
  stock_name: null,
  prices: [],
};
const LINKED_ITEM: CatalogItem = {
  ...SERVICE_ITEM,
  catalog_item_id: "item-stock",
  sku: "WID-1",
  label: "Widget",
  item_kind: "GOOD",
  uom_code: "EA",
  inv_item_id: STOCK_ITEM,
  stock_name: "Widget",
};

interface Sent {
  op: string;
  key: string;
  payload: Record<string, unknown>;
}
let sent: Sent[];
let defaults: StockDefaults;
let defaultsDelayMs: number;
let linkFails: boolean;

const succeeded = (result: Record<string, unknown> = {}) =>
  json({ receipt: { state: "SUCCEEDED", result }, effects: [] });

beforeEach(() => {
  sent = [];
  defaults = FULL;
  defaultsDelayMs = 0;
  linkFails = false;
  configureClientEnvironment({
    apiBaseUrl: "http://finance.test",
    getAccessToken: () => "token",
    getTenantId: () => "tenant-1",
    fetchImpl: vi.fn(async (input: RequestInfo | URL, init: RequestInit = {}) => {
      const url = new URL(String(input));
      if (url.pathname.includes("/commands/")) {
        const op = url.pathname.split("/commands/")[1] ?? "";
        const body = JSON.parse(String(init.body ?? "{}")) as {
          idempotency_key: string;
          payload: Record<string, unknown>;
        };
        sent.push({ op, key: body.idempotency_key, payload: body.payload });
        if (op === "commercial.catalog.upsert")
          return succeeded({ catalog_item_id: CATALOG_ITEM, row_version: 1 });
        if (op === "inventory.item.create") return succeeded({ item_id: STOCK_ITEM });
        if (op === "commercial.catalog.link_stock" && linkFails)
          return json({
            receipt: {
              state: "DENIED",
              error_code: "FORBIDDEN",
              error_reason: "command:stock_sku_mismatch",
            },
            effects: [],
          });
        return succeeded();
      }
      if (url.pathname.endsWith("/context/active_primary_book")) return ok(BOOK);
      if (url.pathname.endsWith("/inventory/stock_defaults")) {
        if (defaultsDelayMs) await new Promise((resolve) => setTimeout(resolve, defaultsDelayMs));
        return ok(defaults);
      }
      if (url.pathname.endsWith("/core/search_accounts"))
        return ok({
          items: [
            {
              id: "f5f5f5f5-f5f5-4f5f-8f5f-f5f5f5f5f5f5",
              account_number: "1400",
              account_name: "Spare parts",
              account_type: "ASSET",
              is_active: true,
            },
          ],
          next_cursor: null,
        });
      if (url.pathname.endsWith("/inventory/list_items"))
        return ok({ items: [], next_cursor: null });
      throw new Error(`Unexpected call: ${url.pathname}`);
    }) as typeof fetch,
  });
});
afterEach(() => {
  cleanup();
  resetClientEnvironment();
  vi.restoreAllMocks();
});

function mount(item: CatalogItem | null = null, onOpenChange: (open: boolean) => void = () => {}) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  return render(
    <QueryClientProvider client={client}>
      <ItemDialog item={item} open onOpenChange={onOpenChange} />
    </QueryClientProvider>,
  );
}

async function fillItem(user: ReturnType<typeof userEvent.setup>, dialog: HTMLElement) {
  await user.type(within(dialog).getByLabelText(/^Code/), "WID-9");
  await user.type(within(dialog).getByLabelText(/^Name/), "Widget nine");
  // The unit is under "More details", which opens itself once stock is tracked.
  if (!within(dialog).queryByLabelText(/^Unit/)) {
    await user.click(within(dialog).getByRole("button", { name: "More details" }));
  }
  await user.type(within(dialog).getByLabelText(/^Unit/), "ea");
}

describe("Track stock in the item dialog", () => {
  it("is offered for goods that are not in stock yet, and not for services or items already linked", async () => {
    const first = mount();
    expect(await screen.findByRole("checkbox", { name: "Track stock" })).toBeTruthy();
    first.unmount();

    mount(SERVICE_ITEM);
    await screen.findByRole("dialog");
    expect(screen.queryByRole("checkbox", { name: "Track stock" })).toBeNull();
    cleanup();

    mount(LINKED_ITEM);
    await screen.findByRole("dialog");
    expect(screen.queryByRole("checkbox", { name: "Track stock" })).toBeNull();
  });

  it("does not offer Track stock for an existing good whose fixed code has lower case letters, and says why", async () => {
    mount({
      ...SERVICE_ITEM,
      catalog_item_id: "item-lower",
      sku: "widget-1",
      label: "Widget",
      item_kind: "GOOD",
      uom_code: "EA",
    });
    const dialog = await screen.findByRole("dialog");
    expect(within(dialog).queryByRole("checkbox", { name: "Track stock" })).toBeNull();
    expect(within(dialog).getByText(/Lowercase codes can't be tracked in stock/)).toBeTruthy();
    expect(within(dialog).getByLabelText(/^Code/)).toHaveProperty("disabled", true);
    expect(within(dialog).queryByText(/Use capital letters/)).toBeNull();
  });

  it("offers Track stock for an existing good whose code is already in capitals", async () => {
    mount({ ...SERVICE_ITEM, catalog_item_id: "item-upper", sku: "WID-2", item_kind: "GOOD" });
    expect(await screen.findByRole("checkbox", { name: "Track stock" })).toBeTruthy();
  });

  it("prefills the three accounts from the workspace's account roles", async () => {
    const user = userEvent.setup();
    mount();
    await user.click(await screen.findByRole("checkbox", { name: "Track stock" }));
    const inventory = await screen.findByRole("combobox", { name: /Inventory account/ });
    expect(inventory.textContent).toMatch(/1300 Inventory/);
    expect(
      screen.getByRole("combobox", { name: /Cost of goods sold account/ }).textContent,
    ).toMatch(/5100 Cost of goods sold/);
    expect(screen.getByRole("combobox", { name: /Stock adjustment account/ }).textContent).toMatch(
      /5999 Stock adjustments/,
    );
    // The accounts are shown by number and name, never by id.
    expect(document.body.textContent).not.toMatch(/a1a1a1a1|b2b2b2b2|c3c3c3c3/);
  });

  it("never guesses an account: an unmapped role stays empty and blocks saving", async () => {
    defaults = { ...FULL, accounts: { ...FULL.accounts, stock_adjustment: null } };
    const user = userEvent.setup();
    mount();
    const dialog = await screen.findByRole("dialog");
    await fillItem(user, dialog);
    await user.click(within(dialog).getByRole("checkbox", { name: "Track stock" }));
    const adjustment = await within(dialog).findByRole("combobox", {
      name: /Stock adjustment account/,
    });
    expect(adjustment.textContent).toMatch(/Choose an account/);
    await user.click(within(dialog).getByRole("button", { name: "Create item" }));
    expect(await within(dialog).findByText("Choose an account.")).toBeTruthy();
    expect(sent).toHaveLength(0);
  });

  it("lets the person pick the missing account, then creates, stocks and links with keys from one client key", async () => {
    defaults = { ...FULL, accounts: { ...FULL.accounts, stock_adjustment: null } };
    const user = userEvent.setup();
    mount();
    const dialog = await screen.findByRole("dialog");
    await fillItem(user, dialog);
    await user.click(within(dialog).getByRole("checkbox", { name: "Track stock" }));
    await user.click(
      await within(dialog).findByRole("combobox", { name: /Stock adjustment account/ }),
    );
    await user.click(await screen.findByRole("option", { name: /1400 Spare parts/ }));
    await user.click(within(dialog).getByRole("button", { name: "Create item" }));
    await waitFor(() => expect(sent).toHaveLength(3));
    expect(sent.map((s) => s.op)).toEqual([
      "commercial.catalog.upsert",
      "inventory.item.create",
      "commercial.catalog.link_stock",
    ]);
    expect(sent[1]?.payload).toEqual({
      sku: "WID-9",
      name: "Widget nine",
      base_uom: "EA",
      inventory_account_id: INVENTORY,
      cogs_account_id: COGS,
      adjustment_account_id: "f5f5f5f5-f5f5-4f5f-8f5f-f5f5f5f5f5f5",
    });
    expect(sent[2]?.payload).toEqual({
      catalog_item_id: CATALOG_ITEM,
      inv_item_id: STOCK_ITEM,
      expected_version: 1,
    });
    const base = sent[0]?.key ?? "";
    expect(base).toMatch(/^catalog-/);
    expect(sent[1]?.key).toBe(`${base}-stock`);
    expect(sent[2]?.key).toBe(`${base}-link`);
  });

  it("requires a unit and a code in capitals before it sends anything", async () => {
    const user = userEvent.setup();
    mount();
    const dialog = await screen.findByRole("dialog");
    await user.type(within(dialog).getByLabelText(/^Code/), "wid-9");
    await user.type(within(dialog).getByLabelText(/^Name/), "Widget nine");
    await user.click(within(dialog).getByRole("checkbox", { name: "Track stock" }));
    await within(dialog).findByRole("combobox", { name: /Inventory account/ });
    await user.click(within(dialog).getByRole("button", { name: "Create item" }));
    expect(await within(dialog).findByText(/Use capital letters for the code/)).toBeTruthy();
    expect(within(dialog).getByText(/Enter the unit the stock is counted in/)).toBeTruthy();
    expect(sent).toHaveLength(0);
  });

  it("says the stock item was created but not linked, and retries only the link", async () => {
    linkFails = true;
    const onOpenChange = vi.fn();
    const user = userEvent.setup();
    mount(null, onOpenChange);
    const dialog = await screen.findByRole("dialog");
    await fillItem(user, dialog);
    await user.click(within(dialog).getByRole("checkbox", { name: "Track stock" }));
    await within(dialog).findByRole("combobox", { name: /Inventory account/ });
    await user.click(within(dialog).getByRole("button", { name: "Create item" }));
    const alert = await within(dialog).findByRole("alert");
    expect(alert.textContent).toMatch(/Stock item created, not linked\./);
    expect(alert.textContent).toMatch(/must be the same as this item's code/);
    expect(dialog.textContent).not.toMatch(/stock_sku_mismatch/);
    // The form cannot be saved again over what already exists.
    expect(within(dialog).getByRole("button", { name: "Create item" })).toHaveProperty(
      "disabled",
      true,
    );

    linkFails = false;
    const before = sent.length;
    await user.click(within(alert).getByRole("button", { name: "Link" }));
    await waitFor(() => expect(sent.length).toBe(before + 1));
    expect(sent.at(-1)?.op).toBe("commercial.catalog.link_stock");
    expect(sent.at(-1)?.payload).toEqual({
      catalog_item_id: CATALOG_ITEM,
      inv_item_id: STOCK_ITEM,
      expected_version: 1,
    });
    await waitFor(() => expect(onOpenChange).toHaveBeenCalledWith(false));
    // Only the link was repeated: the item and the stock item were each sent once.
    expect(sent.filter((s) => s.op === "commercial.catalog.upsert")).toHaveLength(1);
    expect(sent.filter((s) => s.op === "inventory.item.create")).toHaveLength(1);
  });

  it("asks for a costing method here too when none is active", async () => {
    defaults = { ...FULL, costing_policy: null };
    const user = userEvent.setup();
    mount();
    await user.click(await screen.findByRole("checkbox", { name: "Track stock" }));
    expect(await screen.findByText("Choose how stock is valued")).toBeTruthy();
    await user.click(screen.getByRole("button", { name: "Set costing method" }));
    await waitFor(() =>
      expect(sent.some((s) => s.op === "inventory.costing_policy.set")).toBe(true),
    );
  });

  it("shows the account defaults as a loading state, not an empty form", async () => {
    defaultsDelayMs = 100;
    const user = userEvent.setup();
    mount();
    await user.click(await screen.findByRole("checkbox", { name: "Track stock" }));
    expect(screen.getByRole("status", { name: "Loading account defaults" })).toBeTruthy();
    expect(await screen.findByRole("combobox", { name: /Inventory account/ })).toBeTruthy();
  });
});
