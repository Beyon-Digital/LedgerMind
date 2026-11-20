import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { configureClientEnvironment, resetClientEnvironment } from "@finops/api-client";

import { clearWorkspace, resolveActiveWorkspace } from "../../lib/active-workspace";
import { ReorderRules } from "./ReorderRules";
import type { ReorderLine, ReorderSuggestions } from "./turnaroundApi";

const TENANT = "rules-tenant";
const ITEM = "11111111-1111-4111-8111-111111111111";
const MAIN = "22222222-2222-4222-8222-222222222222";
const ANNEX = "66666666-6666-4666-8666-666666666666";
const VENDOR = "33333333-3333-4333-8333-333333333333";

const json = (data: unknown, status = 200) =>
  new Response(JSON.stringify(data), { status, headers: { "content-type": "application/json" } });
const ok = (data: unknown) => json({ ok: true, data });
const page = (items: unknown[]) => ok({ items, next_cursor: null });

const RULE: ReorderLine = {
  item_id: ITEM,
  sku: "WID-1",
  item_name: "Widget",
  warehouse_id: MAIN,
  warehouse_code: "MAIN",
  warehouse_name: "Main warehouse",
  uom: "EA",
  reorder_point: "10",
  reorder_qty: "24",
  lead_time_days: 7,
  rule_version: 2,
  preferred_vendor_party_id: VENDOR,
  vendor_name: "Acme Supplies",
  on_hand: "12",
  reserved: "2",
  on_order: "0",
  open_demand: "4",
  projected: "6",
  due: true,
  suggested_qty: "24",
  last_price: null,
  currency: null,
  price_po_ref: null,
};

const warehouse = (id: string, name: string, code: string) => ({
  warehouse_id: id,
  code,
  name,
  lifecycle: "ACTIVE",
  row_version: 0,
  location_count: 1,
  on_hand_value: "0.0000",
});

interface Sent {
  op: string;
  key: string;
  payload: Record<string, unknown>;
}
let sent: Sent[];
let suggestions: () => Response;
let commandReply: () => Response;

const succeeded = (result: Record<string, unknown>) =>
  json({ receipt: { state: "SUCCEEDED", result }, effects: [] });
const refused = (reason: string) =>
  json({
    receipt: { state: "DENIED", error_code: "VERSION_CONFLICT", error_reason: reason },
    effects: [],
  });

beforeEach(() => {
  sent = [];
  suggestions = () => ok({ items: [RULE], exceptions: [] } satisfies ReorderSuggestions);
  commandReply = () => succeeded({ cleared: false, rule: { row_version: 3 } });
  clearWorkspace();
  resolveActiveWorkspace({
    tenant_mappings: [{ tenant_id: TENANT }],
    active_tenant_context: TENANT,
  });
  configureClientEnvironment({
    apiBaseUrl: "http://finance.test",
    getAccessToken: () => "token",
    getTenantId: () => TENANT,
    fetchImpl: vi.fn(async (input: RequestInfo | URL, init: RequestInit = {}) => {
      const url = new URL(String(input));
      if (url.pathname.includes("/commands/")) {
        const op = url.pathname.split("/commands/")[1] ?? "";
        const body = JSON.parse(String(init.body ?? "{}")) as {
          idempotency_key: string;
          payload: Record<string, unknown>;
        };
        sent.push({ op, key: body.idempotency_key, payload: body.payload });
        return commandReply();
      }
      if (url.pathname.includes("/outcomes/")) return json({}, 503);
      if (url.pathname.endsWith("/inventory/reorder_suggestions")) return suggestions();
      if (url.pathname.endsWith("/inventory/list_warehouses")) {
        return page([warehouse(MAIN, "Main warehouse", "MAIN"), warehouse(ANNEX, "Annex", "ANX")]);
      }
      if (url.pathname.endsWith("/commercial/search_parties")) {
        return page([
          {
            party_id: VENDOR,
            display_name: "Acme Supplies",
            party_kind: "ORGANIZATION",
            status: "ACTIVE",
            external_ref: null,
            roles: ["VENDOR"],
            email: null,
            phone: null,
            tax_id: null,
            row_version: 1,
            sort_key: "acme",
          },
        ]);
      }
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
      <ReorderRules item={{ item_id: ITEM, name: "Widget", base_uom: "EA" }} />
    </QueryClientProvider>,
  );
}

describe("ReorderRules", () => {
  it("shows a loading state, then each rule with where the item stands against it", async () => {
    mount();
    expect(screen.getByRole("status", { name: "Loading reorder rules" })).toBeTruthy();
    const list = await screen.findByRole("list", { name: "Reorder rules" });
    expect(within(list).getByText("Main warehouse")).toBeTruthy();
    // Status in words and an icon, not colour alone.
    expect(within(list).getByText("At or below the reorder point. Order 24 EA.")).toBeTruthy();
    expect(
      within(list).getByText(
        "Reorder at or below 10 EA, 24 EA at a time from Acme Supplies. Lead time 7 days.",
      ),
    ).toBeTruthy();
    expect(
      within(list).getByText(
        "Projected available 6 EA: 12 on hand, less 2 reserved, less 4 promised to customers.",
      ),
    ).toBeTruthy();
    expect(document.body.textContent).not.toMatch(/11111111|22222222|33333333/);
  });

  it("says a rule above its point is above it", async () => {
    suggestions = () =>
      ok({
        items: [{ ...RULE, due: false, suggested_qty: null, projected: "40" }],
        exceptions: [],
      } satisfies ReorderSuggestions);
    mount();
    expect(await screen.findByText("Above the reorder point.")).toBeTruthy();
  });

  it("explains an empty list in one sentence with one action", async () => {
    suggestions = () => ok({ items: [], exceptions: [] } satisfies ReorderSuggestions);
    mount();
    expect(
      await screen.findByText(
        "No reorder rules for this item yet. Add one to be told when stock runs low.",
      ),
    ).toBeTruthy();
    expect(await screen.findAllByRole("button", { name: "Add a reorder rule" })).toHaveLength(1);
  });

  it("shows a rule that could not be judged instead of skipping it", async () => {
    suggestions = () =>
      ok({
        items: [],
        exceptions: [
          {
            item_id: ITEM,
            sku: "WID-1",
            item_name: "Widget",
            warehouse_id: MAIN,
            warehouse_code: "MAIN",
            warehouse_name: "Main warehouse",
            reason: "unit_not_convertible",
            units: ["PALLET"],
          },
        ],
      } satisfies ReorderSuggestions);
    mount();
    expect(await screen.findByText(/cannot be judged/)).toBeTruthy();
    expect(screen.getByText(/is in PALLET, and this item has no conversion/)).toBeTruthy();
  });

  it("shows an inline error with a way to try again", async () => {
    let fail = true;
    suggestions = () =>
      fail
        ? json({ error: { message: "Rules are unavailable." } }, 500)
        : ok({ items: [RULE], exceptions: [] } satisfies ReorderSuggestions);
    mount();
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toMatch(/Reorder rules could not be loaded/);
    fail = false;
    await userEvent.click(within(alert).getByRole("button", { name: "Try again" }));
    expect(await screen.findByRole("list", { name: "Reorder rules" })).toBeTruthy();
  });

  it("adds a rule to a warehouse that has none, checking the form first", async () => {
    const user = userEvent.setup();
    mount();
    await screen.findByRole("list", { name: "Reorder rules" });
    await user.click(await screen.findByRole("button", { name: "Add a reorder rule" }));
    const dialog = await screen.findByRole("dialog", { name: "Add a reorder rule" });
    // Only the warehouse without a rule is offered.
    await user.click(within(dialog).getByRole("combobox", { name: /Warehouse/ }));
    expect(screen.queryByRole("option", { name: "Main warehouse" })).toBeNull();
    await user.click(await screen.findByRole("option", { name: "Annex" }));

    await user.click(within(dialog).getByRole("button", { name: "Save rule" }));
    expect(await within(dialog).findByText("Enter a reorder point.")).toBeTruthy();
    expect(within(dialog).getByText("Enter a reorder quantity.")).toBeTruthy();
    expect(sent).toHaveLength(0);

    await user.type(within(dialog).getByLabelText(/^Reorder point/), "5");
    await user.type(within(dialog).getByLabelText(/^Reorder quantity/), "12.5");
    const lead = within(dialog).getByLabelText(/^Lead time/);
    await user.clear(lead);
    await user.type(lead, "9");
    await user.click(within(dialog).getByRole("button", { name: "Save rule" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]?.op).toBe("inventory.replenishment.set");
    expect(sent[0]?.payload).toEqual({
      item_id: ITEM,
      warehouse_id: ANNEX,
      expected_version: 0,
      reorder_point: "5",
      reorder_qty: "12.5",
      lead_time_days: 9,
      preferred_vendor_party_id: null,
    });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  });

  it("changes a rule under the version it read and keeps its vendor", async () => {
    const user = userEvent.setup();
    mount();
    await user.click(
      await screen.findByRole("button", { name: "Change the reorder rule at Main warehouse" }),
    );
    const dialog = await screen.findByRole("dialog", {
      name: "Change the reorder rule at Main warehouse",
    });
    expect((within(dialog).getByLabelText(/^Reorder point/) as HTMLInputElement).value).toBe("10");
    expect(within(dialog).getByText("Acme Supplies")).toBeTruthy();
    const point = within(dialog).getByLabelText(/^Reorder point/);
    await user.clear(point);
    await user.type(point, "15");
    await user.click(within(dialog).getByRole("button", { name: "Save rule" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]?.payload).toMatchObject({
      warehouse_id: MAIN,
      expected_version: 2,
      reorder_point: "15",
      reorder_qty: "24",
      lead_time_days: 7,
      preferred_vendor_party_id: VENDOR,
    });
  });

  it("says a rule someone else changed in words and lets the person try again with a new key", async () => {
    commandReply = () => refused("command:inv_replenishment_rules:abc:def");
    const user = userEvent.setup();
    mount();
    await user.click(
      await screen.findByRole("button", { name: "Change the reorder rule at Main warehouse" }),
    );
    const dialog = await screen.findByRole("dialog");
    await user.click(within(dialog).getByRole("button", { name: "Save rule" }));
    expect(
      await within(dialog).findByText(
        "This reorder rule changed or is gone. Reload the page and try again.",
      ),
    ).toBeTruthy();
    expect(dialog.textContent).not.toMatch(/inv_replenishment_rules|VERSION_CONFLICT/);
    commandReply = () => succeeded({ cleared: false, rule: { row_version: 3 } });
    await user.click(within(dialog).getByRole("button", { name: "Save rule" }));
    await waitFor(() => expect(sent).toHaveLength(2));
    // A final refusal is not retried under the same key.
    expect(sent[1]?.key).not.toBe(sent[0]?.key);
  });

  it("keeps its key and says so when it cannot tell whether the change was recorded", async () => {
    commandReply = () => json({ error: { message: "bad gateway" } }, 502);
    const user = userEvent.setup();
    mount();
    await user.click(
      await screen.findByRole("button", { name: "Change the reorder rule at Main warehouse" }),
    );
    const dialog = await screen.findByRole("dialog");
    await user.click(within(dialog).getByRole("button", { name: "Save rule" }));
    expect(
      await within(dialog).findByText(/could not confirm whether this was recorded/),
    ).toBeTruthy();
    expect(within(dialog).queryByText(/Nothing was recorded/)).toBeNull();
    const firstKey = sent[0]?.key;
    commandReply = () => succeeded({ cleared: false, rule: { row_version: 3 } });
    await user.click(within(dialog).getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(sent.length).toBeGreaterThan(1));
    expect(sent.at(-1)?.key).toBe(firstKey);
  });

  it("removes a rule only after a confirm dialog that names it and holds the one filled danger button", async () => {
    const user = userEvent.setup();
    commandReply = () => succeeded({ cleared: true, rule: null });
    mount();
    const trigger = await screen.findByRole("button", {
      name: "Remove the reorder rule at Main warehouse",
    });
    await user.click(trigger);
    const dialog = await screen.findByRole("dialog", {
      name: "Remove the reorder rule for Widget at Main warehouse?",
    });
    expect(sent).toHaveLength(0);
    expect(within(dialog).getByText(/You can add the rule again at any time/)).toBeTruthy();
    // Keep is the way out.
    await user.click(within(dialog).getByRole("button", { name: "Keep rule" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(sent).toHaveLength(0);

    await user.click(trigger);
    const again = await screen.findByRole("dialog");
    await user.click(within(again).getByRole("button", { name: "Remove rule" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]?.payload).toEqual({
      item_id: ITEM,
      warehouse_id: MAIN,
      expected_version: 2,
      clear: true,
    });
  });
});
