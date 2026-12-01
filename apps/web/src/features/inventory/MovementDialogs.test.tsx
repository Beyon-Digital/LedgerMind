import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { configureClientEnvironment, resetClientEnvironment } from "@finops/api-client";

import type { StockBalanceRow, TransferRow } from "../../lib/workbench";
import { RevalueDialog, WriteOffDialog } from "./AdjustValueDialogs";
import { CountStockDialog } from "./CountStockDialog";
import { MoveStockDialog } from "./MoveStockDialog";
import type { MovementItem } from "./movementData";
import { ReceiveStockDialog } from "./ReceiveStockDialog";
import type { LocationRow, StockDefaults, WarehouseRow } from "./stockApi";
import { TransfersInTransit } from "./TransfersInTransit";

const json = (data: unknown, status = 200) =>
  new Response(JSON.stringify(data), { status, headers: { "content-type": "application/json" } });
const ok = (data: unknown) => json({ ok: true, data });
const page = (items: unknown[]) => ok({ items, next_cursor: null });

const BOOK = "eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee";
const ITEM_ID = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
const MAIN_ID = "11111111-1111-4111-8111-111111111111";
const NORTH_ID = "22222222-2222-4222-8222-222222222222";
const MAIN_LOC = "33333333-3333-4333-8333-333333333333";
const NORTH_LOC = "44444444-4444-4444-8444-444444444444";
const TRANSFER_ID = "55555555-5555-4555-8555-555555555555";

const ITEM: MovementItem = {
  item_id: ITEM_ID,
  sku: "WID-001",
  name: "Blue widget",
  base_uom: "EA",
};

const warehouse = (id: string, code: string, name: string): WarehouseRow => ({
  warehouse_id: id,
  code,
  name,
  lifecycle: "ACTIVE",
  row_version: 0,
  location_count: 1,
  on_hand_value: "0.0000",
});
const MAIN = warehouse(MAIN_ID, "MAIN", "Main warehouse");
const NORTH = warehouse(NORTH_ID, "NORTH", "North warehouse");

const location = (id: string, warehouseId: string, code: string): LocationRow => ({
  location_id: id,
  warehouse_id: warehouseId,
  warehouse_code: code,
  warehouse_name: code,
  code,
  is_default: true,
  lifecycle: "ACTIVE",
  row_version: 0,
});
const LOCATIONS = [location(MAIN_LOC, MAIN_ID, "MAIN"), location(NORTH_LOC, NORTH_ID, "NORTH")];

const POLICY: StockDefaults["costing_policy"] = {
  policy_id: "66666666-6666-4666-8666-666666666666",
  method: "WEIGHTED_AVERAGE",
  version: 1,
  effective_from: "2026-01-01",
};
const ACCOUNT = (number: string, name: string) => ({
  account_id: `acct-${number}`,
  account_number: number,
  account_name: name,
});
const DEFAULTS: StockDefaults = {
  book_id: BOOK,
  accounts: {
    inventory: ACCOUNT("1300", "Inventory"),
    cogs: ACCOUNT("5100", "Cost of goods sold"),
    stock_adjustment: ACCOUNT("5999", "Stock adjustments"),
    grni: ACCOUNT("2999", "Goods received not invoiced"),
  },
  costing_policy: POLICY,
};

const balanceRow = (
  warehouseId: string,
  locationId: string,
  qty: string,
  value: string,
  unitCost: string,
  version: number,
  reserved = "0",
): StockBalanceRow => ({
  item_id: ITEM_ID,
  warehouse_id: warehouseId,
  location_id: locationId,
  entity_id: "entity",
  qty_physical: qty,
  qty_reserved: reserved,
  unit_cost: unitCost,
  value,
  last_movement_seq: 1,
  row_version: version,
});

const transferRow = (): TransferRow => ({
  transfer_id: TRANSFER_ID,
  item_id: ITEM_ID,
  from_warehouse_id: MAIN_ID,
  to_warehouse_id: NORTH_ID,
  from_location_id: MAIN_LOC,
  to_location_id: NORTH_LOC,
  entity_id: "entity",
  qty_shipped: "5",
  qty_received: "1",
  qty_returned: "0",
  unit_cost: "10.0000",
  value_shipped: "50.0000",
  value_received: "10.0000",
  state: "IN_TRANSIT",
  source_document_id: null,
  costing_policy_id: POLICY?.policy_id ?? null,
  dispatch_date: "2026-06-15",
  row_version: 2,
});

interface Sent {
  op: string;
  key: string;
  payload: Record<string, unknown>;
}
let sent: Sent[];
let warehouses: WarehouseRow[];
let stockDefaults: StockDefaults;
let balances: () => StockBalanceRow[];
let transfers: TransferRow[];
let commandReply: (op: string) => Response;
let defaultsReply: () => Response;

const succeeded = (result: Record<string, unknown> = {}) =>
  json({ receipt: { state: "SUCCEEDED", result }, effects: [] });
const refused = (reason: string) =>
  json({
    receipt: { state: "DENIED", error_code: "FORBIDDEN", error_reason: reason },
    effects: [],
  });
const movement = (qty: string, value: string) => ({
  movement: { qty_delta: "0", value_delta: "0.0000" },
  balance: { qty_physical: qty, value },
});

beforeEach(() => {
  sent = [];
  warehouses = [MAIN];
  stockDefaults = DEFAULTS;
  balances = () => [];
  transfers = [transferRow()];
  commandReply = () => succeeded();
  defaultsReply = () => ok(stockDefaults);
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
        return commandReply(op);
      }
      if (url.pathname.includes("/outcomes/")) return json({}, 503);
      if (url.pathname.endsWith("/context/active_primary_book")) return ok(BOOK);
      if (url.pathname.endsWith("/inventory/list_warehouses")) return page(warehouses);
      if (url.pathname.endsWith("/inventory/list_locations")) {
        const wanted = url.searchParams.get("warehouse_id");
        return page(LOCATIONS.filter((l) => !wanted || l.warehouse_id === wanted));
      }
      if (url.pathname.endsWith("/inventory/stock_defaults")) return defaultsReply();
      if (url.pathname.endsWith("/inventory/list_balances")) {
        const wanted = url.searchParams.get("warehouse_id");
        return page(balances().filter((b) => !wanted || b.warehouse_id === wanted));
      }
      if (url.pathname.endsWith("/inventory/list_transfers")) return page(transfers);
      if (url.pathname.endsWith("/inventory/list_items")) {
        return page([
          {
            item_id: ITEM_ID,
            sku: "WID-001",
            name: "Blue widget",
            base_uom: "EA",
            lifecycle: "ACTIVE",
            qty_on_hand: "10",
            qty_reserved: "0",
            stock_value: "100.0000",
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

function mount(ui: React.JSX.Element) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  return render(<QueryClientProvider client={client}>{ui}</QueryClientProvider>);
}

const ONE_WAREHOUSE_BALANCE = () => [balanceRow(MAIN_ID, MAIN_LOC, "10", "100.0000", "10.0000", 7)];

describe("Receive stock", () => {
  it("shows what the receipt adds before it is sent, then sends exact text and reports the server's result", async () => {
    const onDone = vi.fn();
    const onOpenChange = vi.fn();
    mount(<ReceiveStockDialog item={ITEM} onOpenChange={onOpenChange} onDone={onDone} />);
    await userEvent.type(await screen.findByLabelText(/^Quantity/), "10");
    await userEvent.type(screen.getByLabelText(/^Cost of one/), "2.5");

    // 10 x 2.5 adds 25.0000 to an empty shelf: the value added and the value after.
    expect(await screen.findAllByText("25.0000")).toHaveLength(2);
    expect(screen.getByText("10 EA")).toBeInTheDocument();

    commandReply = () => succeeded(movement("10", "25.0000"));
    await userEvent.click(screen.getByRole("button", { name: "Receive stock" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]?.op).toBe("inventory.receipt");
    expect(sent[0]?.payload).toMatchObject({
      item_id: ITEM_ID,
      warehouse_id: MAIN_ID,
      location_id: null,
      qty: "10",
      unit_cost: "2.5000",
      offset_account_number: "2999",
      book_id: BOOK,
      is_return: false,
    });
    expect(String(sent[0]?.payload.accounting_date)).toMatch(/^\d{4}-\d{2}-\d{2}$/);
    await waitFor(() =>
      expect(onDone).toHaveBeenCalledWith(
        "Received 10 EA of Blue widget. On hand is now 10 EA, worth 25.0000.",
      ),
    );
    expect(onOpenChange).toHaveBeenCalledWith(false);
  });

  it("adds to what is already there", async () => {
    balances = ONE_WAREHOUSE_BALANCE;
    mount(
      <ReceiveStockDialog item={ITEM} onOpenChange={() => undefined} onDone={() => undefined} />,
    );
    await userEvent.type(await screen.findByLabelText(/^Quantity/), "5");
    await userEvent.type(screen.getByLabelText(/^Cost of one/), "12.5");
    expect(await screen.findByText("62.5000")).toBeInTheDocument();
    expect(screen.getByText("15 EA")).toBeInTheDocument();
    expect(screen.getByText("162.5000")).toBeInTheDocument();
  });

  it("asks for what is missing and sends nothing", async () => {
    mount(
      <ReceiveStockDialog item={ITEM} onOpenChange={() => undefined} onDone={() => undefined} />,
    );
    await userEvent.click(await screen.findByRole("button", { name: "Receive stock" }));
    expect(await screen.findByText(/Enter the quantity/)).toBeInTheDocument();
    expect(screen.getByText(/Enter the cost of one unit/)).toBeInTheDocument();
    expect(sent).toHaveLength(0);
  });

  it("refuses a cost with more than four decimals", async () => {
    mount(
      <ReceiveStockDialog item={ITEM} onOpenChange={() => undefined} onDone={() => undefined} />,
    );
    await userEvent.type(await screen.findByLabelText(/^Quantity/), "1");
    await userEvent.type(screen.getByLabelText(/^Cost of one/), "1.23456");
    await userEvent.click(screen.getByRole("button", { name: "Receive stock" }));
    expect(await screen.findByText(/up to 4 decimals/)).toBeInTheDocument();
    expect(sent).toHaveLength(0);
  });

  it("says a refusal in words, with the date to use, never the raw reason", async () => {
    mount(
      <ReceiveStockDialog item={ITEM} onOpenChange={() => undefined} onDone={() => undefined} />,
    );
    await userEvent.type(await screen.findByLabelText(/^Quantity/), "1");
    await userEvent.type(screen.getByLabelText(/^Cost of one/), "3");
    commandReply = () => refused("command:backdated_before_issue:2026-06-10:2026-06-15");
    await userEvent.click(screen.getByRole("button", { name: "Receive stock" }));
    expect(await screen.findByText(/Stock already went out on 2026-06-15/)).toBeInTheDocument();
    expect(document.body.textContent).not.toMatch(/backdated_before_issue/);
  });

  it("is blocked, with a way forward, until a costing method is chosen", async () => {
    stockDefaults = { ...DEFAULTS, costing_policy: null };
    mount(
      <ReceiveStockDialog item={ITEM} onOpenChange={() => undefined} onDone={() => undefined} />,
    );
    expect(await screen.findByText("Choose a costing method first.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Open warehouses" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Receive stock" })).toBeDisabled();
  });

  it("leaves the credit account empty when its role is unmapped: an account is never guessed", async () => {
    stockDefaults = { ...DEFAULTS, accounts: { ...DEFAULTS.accounts, grni: null } };
    mount(
      <ReceiveStockDialog item={ITEM} onOpenChange={() => undefined} onDone={() => undefined} />,
    );
    await userEvent.type(await screen.findByLabelText(/^Quantity/), "1");
    await userEvent.type(screen.getByLabelText(/^Cost of one/), "3");
    await userEvent.click(screen.getByRole("button", { name: "Receive stock" }));
    expect(await screen.findByText("Choose an account.")).toBeInTheDocument();
    expect(sent).toHaveLength(0);
  });
});

describe("Count stock", () => {
  const dialog = (extra: Partial<React.ComponentProps<typeof CountStockDialog>> = {}) => (
    <CountStockDialog
      item={ITEM}
      adjustmentFallback={null}
      onOpenChange={() => undefined}
      onDone={() => undefined}
      {...extra}
    />
  );

  it("shows the difference and its value, and carries the balance version it was computed from", async () => {
    balances = ONE_WAREHOUSE_BALANCE;
    const onDone = vi.fn();
    mount(dialog({ onDone }));
    await userEvent.type(await screen.findByLabelText(/^Counted quantity/), "8");
    expect(await screen.findByText("-2 EA")).toBeInTheDocument();
    expect(screen.getByText("-20.0000")).toBeInTheDocument();
    expect(screen.getByText("10 EA")).toBeInTheDocument();

    commandReply = () => succeeded(movement("8", "80.0000"));
    await userEvent.click(screen.getByRole("button", { name: "Post count" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]?.op).toBe("inventory.adjust");
    expect(sent[0]?.payload).toMatchObject({
      item_id: ITEM_ID,
      warehouse_id: MAIN_ID,
      kind: "QTY",
      qty_delta: "-2",
      value_delta: null,
      offset_account_number: "5999",
      reason: "Stock count",
      expected_balance_version: 7,
    });
    await waitFor(() =>
      expect(onDone).toHaveBeenCalledWith(
        "Counted Blue widget. On hand is now 8 EA, worth 80.0000.",
      ),
    );
  });

  it("counts an empty shelf against version zero", async () => {
    mount(dialog());
    await userEvent.type(await screen.findByLabelText(/^Counted quantity/), "3");
    expect(await screen.findByText("+3 EA")).toBeInTheDocument();
    expect(screen.getByText("Adds stock at zero cost.")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Post count" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]?.payload).toMatchObject({ qty_delta: "3", expected_balance_version: 0 });
  });

  it("posts nothing when the count agrees with the balance", async () => {
    balances = ONE_WAREHOUSE_BALANCE;
    mount(dialog());
    await userEvent.type(await screen.findByLabelText(/^Counted quantity/), "10");
    expect(await screen.findByText("Count matches the balance.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Post count" })).toBeDisabled();
    expect(sent).toHaveLength(0);
  });

  it("reloads the balance after a stale count, and the next submit carries the new version", async () => {
    let current = balanceRow(MAIN_ID, MAIN_LOC, "10", "100.0000", "10.0000", 7);
    balances = () => [current];
    mount(dialog());
    await userEvent.type(await screen.findByLabelText(/^Counted quantity/), "8");
    expect(await screen.findByText("-2 EA")).toBeInTheDocument();

    // Someone receives 2 more before the count is submitted.
    current = balanceRow(MAIN_ID, MAIN_LOC, "12", "120.0000", "10.0000", 8);
    commandReply = () => refused(`command:stale_count:${ITEM_ID}:${MAIN_ID}:expected=7:actual=8`);
    await userEvent.click(screen.getByRole("button", { name: "Post count" }));
    expect(
      await screen.findByText(/stock changed after you opened this count/),
    ).toBeInTheDocument();
    expect(document.body.textContent).not.toMatch(/stale_count/);
    // The balance is read again and the difference is recomputed from it.
    expect(await screen.findByText("-4 EA")).toBeInTheDocument();
    expect(screen.getByText("12 EA")).toBeInTheDocument();

    commandReply = () => succeeded(movement("8", "80.0000"));
    await userEvent.click(screen.getByRole("button", { name: "Post count" }));
    await waitFor(() => expect(sent).toHaveLength(2));
    expect(sent[1]?.payload).toMatchObject({ qty_delta: "-4", expected_balance_version: 8 });
    // A refusal is final, so the next attempt is a new command under a new key.
    expect(sent[1]?.key).not.toBe(sent[0]?.key);
  });

  it("prices extra units at the average the server computes, not at the four-place cost the read shows", async () => {
    // 3 units worth 10.0000 average 3.33333333; the read shows 3.3333.
    balances = () => [balanceRow(MAIN_ID, MAIN_LOC, "3", "10.0000", "3.3333", 4)];
    mount(dialog());
    await userEvent.type(await screen.findByLabelText(/^Counted quantity/), "6");
    // round4(3 x 3.33333333) = 10.0000, not 3 x 3.3333 = 9.9999.
    expect(await screen.findByText("+10.0000")).toBeInTheDocument();
    expect(document.body.textContent).not.toMatch(/9\.9999/);
  });

  it("refuses a count below the reserved quantity in words about the count, and sends nothing", async () => {
    balances = () => [balanceRow(MAIN_ID, MAIN_LOC, "5", "50.0000", "10.0000", 7, "2")];
    mount(dialog());
    await userEvent.type(await screen.findByLabelText(/^Counted quantity/), "1");
    await userEvent.click(screen.getByRole("button", { name: "Post count" }));
    expect(await screen.findByText(/2 EA of this stock is reserved/)).toBeInTheDocument();
    expect(document.body.textContent).not.toMatch(/Lower the quantity/);
    expect(sent).toHaveLength(0);

    // Counting exactly the reserved quantity is allowed.
    await userEvent.clear(screen.getByLabelText(/^Counted quantity/));
    await userEvent.type(screen.getByLabelText(/^Counted quantity/), "2");
    await userEvent.click(screen.getByRole("button", { name: "Post count" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]?.payload).toMatchObject({ qty_delta: "-3" });
  });

  it("words a server refusal for reserved stock as a count, not as a quantity to lower", async () => {
    balances = ONE_WAREHOUSE_BALANCE;
    mount(dialog());
    await userEvent.type(await screen.findByLabelText(/^Counted quantity/), "1");
    commandReply = () =>
      refused(`command:insufficient_available:${ITEM_ID}:${MAIN_ID}:have=3.00000000:need=9`);
    await userEvent.click(screen.getByRole("button", { name: "Post count" }));
    expect(await screen.findByText(/count cannot be lower than the reserved/)).toBeInTheDocument();
    expect(document.body.textContent).not.toMatch(/Lower the quantity/);
  });

  it("uses the item's own adjustment account when the workspace has not mapped the role", async () => {
    balances = ONE_WAREHOUSE_BALANCE;
    stockDefaults = { ...DEFAULTS, accounts: { ...DEFAULTS.accounts, stock_adjustment: null } };
    mount(dialog({ adjustmentFallback: ACCOUNT("5555", "Shrinkage") }));
    await userEvent.type(await screen.findByLabelText(/^Counted quantity/), "9");
    expect(await screen.findByText("-1 EA")).toBeInTheDocument();
    await waitFor(() => expect(screen.getByRole("button", { name: "Post count" })).toBeEnabled());
    await userEvent.click(screen.getByRole("button", { name: "Post count" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]?.payload).toMatchObject({ offset_account_number: "5555" });
  });

  it("says there is nowhere to post when no adjustment account exists", async () => {
    stockDefaults = { ...DEFAULTS, accounts: { ...DEFAULTS.accounts, stock_adjustment: null } };
    mount(dialog());
    expect(await screen.findByText("No stock adjustment account set.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Post count" })).toBeDisabled();
  });
});

describe("Write off stock", () => {
  const writeOff = (onDone = vi.fn()) => (
    <WriteOffDialog
      item={ITEM}
      adjustmentFallback={null}
      onOpenChange={() => undefined}
      onDone={onDone}
    />
  );

  it("asks first, names the stock and what cannot be undone, and only then writes it off", async () => {
    balances = ONE_WAREHOUSE_BALANCE;
    const onDone = vi.fn();
    mount(writeOff(onDone));
    await userEvent.type(await screen.findByLabelText(/^Quantity to write off/), "3");
    await userEvent.type(screen.getByLabelText(/^Reason/), "Water damage");
    expect(await screen.findByText("30.0000")).toBeInTheDocument();
    expect(screen.getByText("7 EA")).toBeInTheDocument();

    await userEvent.click(screen.getByRole("button", { name: "Review write-off" }));
    expect(
      await screen.findByRole("heading", { name: "Write off 3 EA of Blue widget?" }),
    ).toBeInTheDocument();
    expect(screen.getByText(/This cannot be undone/)).toBeInTheDocument();
    expect(screen.getByText(/Reason: Water damage/)).toBeInTheDocument();
    // Nothing has been sent yet.
    expect(sent).toHaveLength(0);

    commandReply = () => succeeded(movement("7", "70.0000"));
    await userEvent.click(screen.getByRole("button", { name: "Write off stock" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]?.op).toBe("inventory.adjust");
    expect(sent[0]?.payload).toMatchObject({
      kind: "QTY",
      qty_delta: "-3",
      value_delta: null,
      reason: "Water damage",
      offset_account_number: "5999",
      expected_balance_version: null,
    });
    await waitFor(() =>
      expect(onDone).toHaveBeenCalledWith(
        "Wrote off 3 EA of Blue widget. On hand is now 7 EA, worth 70.0000.",
      ),
    );
  });

  it("can step back from the confirmation without sending anything", async () => {
    balances = ONE_WAREHOUSE_BALANCE;
    mount(writeOff());
    await userEvent.type(await screen.findByLabelText(/^Quantity to write off/), "3");
    await userEvent.type(screen.getByLabelText(/^Reason/), "Expired");
    await userEvent.click(screen.getByRole("button", { name: "Review write-off" }));
    await userEvent.click(await screen.findByRole("button", { name: "Back" }));
    expect(await screen.findByRole("heading", { name: "Write off stock" })).toBeInTheDocument();
    expect(sent).toHaveLength(0);
  });

  it("refuses more than is available, reserved stock included, and needs a reason", async () => {
    balances = () => [balanceRow(MAIN_ID, MAIN_LOC, "10", "100.0000", "10.0000", 7, "4")];
    mount(writeOff());
    await userEvent.type(await screen.findByLabelText(/^Quantity to write off/), "7");
    await userEvent.click(screen.getByRole("button", { name: "Review write-off" }));
    expect(
      await screen.findByText("Only 6 EA is available. Lower the quantity."),
    ).toBeInTheDocument();
    expect(screen.getByText("Say why, in a few words.")).toBeInTheDocument();
    expect(sent).toHaveLength(0);
  });

  it("says a refusal in words and returns to the form", async () => {
    balances = ONE_WAREHOUSE_BALANCE;
    mount(writeOff());
    await userEvent.type(await screen.findByLabelText(/^Quantity to write off/), "3");
    await userEvent.type(screen.getByLabelText(/^Reason/), "Lost");
    await userEvent.click(screen.getByRole("button", { name: "Review write-off" }));
    commandReply = () =>
      refused(`command:insufficient_available:${ITEM_ID}:${MAIN_ID}:have=1.00000000:need=3`);
    await userEvent.click(await screen.findByRole("button", { name: "Write off stock" }));
    expect(await screen.findByText(/Only 1 is available/)).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "Write off stock" })).toBeInTheDocument();
  });
});

describe("When the outcome of a command is not known", () => {
  const writeOff = (onDone = vi.fn()) => (
    <WriteOffDialog
      item={ITEM}
      adjustmentFallback={null}
      onOpenChange={() => undefined}
      onDone={onDone}
    />
  );

  it("keeps the key, does not say nothing was recorded, locks the form, and a second submit is the same command", async () => {
    balances = ONE_WAREHOUSE_BALANCE;
    const onDone = vi.fn();
    mount(writeOff(onDone));
    await userEvent.type(await screen.findByLabelText(/^Quantity to write off/), "3");
    await userEvent.type(screen.getByLabelText(/^Reason/), "Water damage");
    await userEvent.click(screen.getByRole("button", { name: "Review write-off" }));

    // The connection drops: the command, its same-key retry and the lookup all fail.
    commandReply = () => json({}, 503);
    await userEvent.click(await screen.findByRole("button", { name: "Write off stock" }));
    expect(
      await screen.findByText(/could not confirm whether this was recorded/),
    ).toBeInTheDocument();
    expect(document.body.textContent).not.toMatch(/Nothing was recorded/);
    expect(onDone).not.toHaveBeenCalled();
    // Still on the confirmation, with no way back to edit what was sent.
    expect(screen.getByRole("button", { name: "Back" })).toBeDisabled();

    commandReply = () => succeeded(movement("7", "70.0000"));
    await userEvent.click(screen.getByRole("button", { name: "Write off stock" }));
    await waitFor(() => expect(onDone).toHaveBeenCalled());
    expect(new Set(sent.map((s) => s.key)).size).toBe(1);
    expect(new Set(sent.map((s) => JSON.stringify(s.payload))).size).toBe(1);
  });

  it("locks a revaluation form to what was sent until the outcome is confirmed", async () => {
    balances = ONE_WAREHOUSE_BALANCE;
    mount(
      <RevalueDialog
        item={ITEM}
        adjustmentFallback={null}
        onOpenChange={() => undefined}
        onDone={() => undefined}
      />,
    );
    await userEvent.type(await screen.findByLabelText(/^Change in value/), "5");
    await userEvent.type(screen.getByLabelText(/^Reason/), "Supplier credit");
    commandReply = () => json({}, 503);
    await userEvent.click(screen.getByRole("button", { name: "Post revaluation" }));
    expect(
      await screen.findByText(/could not confirm whether this was recorded/),
    ).toBeInTheDocument();
    expect(screen.getByLabelText(/^Change in value/)).toBeDisabled();
    expect(screen.getByLabelText(/^Reason/)).toBeDisabled();
  });

  it("applies to receipts, moves and transfer receipts as well", async () => {
    mount(
      <ReceiveStockDialog item={ITEM} onOpenChange={() => undefined} onDone={() => undefined} />,
    );
    await userEvent.type(await screen.findByLabelText(/^Quantity/), "2");
    await userEvent.type(screen.getByLabelText(/^Cost of one/), "3");
    commandReply = () => json({}, 503);
    await userEvent.click(screen.getByRole("button", { name: "Receive stock" }));
    expect(
      await screen.findByText(/could not confirm whether this was recorded/),
    ).toBeInTheDocument();
    const firstKey = sent[0]?.key;
    await userEvent.click(screen.getByRole("button", { name: "Receive stock" }));
    await waitFor(() => expect(sent.length).toBeGreaterThan(2));
    expect(new Set(sent.map((s) => s.key))).toEqual(new Set([firstKey]));
  });
});

describe("When the stock settings cannot be read", () => {
  it("says so with a way to try again, instead of saying nothing is set up", async () => {
    balances = ONE_WAREHOUSE_BALANCE;
    defaultsReply = () => json({}, 500);
    mount(
      <CountStockDialog
        item={ITEM}
        adjustmentFallback={null}
        onOpenChange={() => undefined}
        onDone={() => undefined}
      />,
    );
    expect(await screen.findByText(/stock settings could not be read/)).toBeInTheDocument();
    expect(document.body.textContent).not.toMatch(/Choose a costing method first/);
    expect(document.body.textContent).not.toMatch(/No stock adjustment account set/);
    expect(screen.getByRole("button", { name: "Post count" })).toBeDisabled();

    defaultsReply = () => ok(stockDefaults);
    await userEvent.click(screen.getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(screen.queryByText(/stock settings could not be read/)).toBeNull());
    await userEvent.type(await screen.findByLabelText(/^Counted quantity/), "9");
    expect(screen.getByRole("button", { name: "Post count" })).toBeEnabled();
  });
});

describe("Revalue stock", () => {
  const revalue = () => (
    <RevalueDialog
      item={ITEM}
      adjustmentFallback={null}
      onOpenChange={() => undefined}
      onDone={() => undefined}
    />
  );

  it("moves value only, with a reason, and shows the value after", async () => {
    balances = ONE_WAREHOUSE_BALANCE;
    mount(revalue());
    await userEvent.type(await screen.findByLabelText(/^Change in value/), "-25");
    await userEvent.type(screen.getByLabelText(/^Reason/), "Supplier credit");
    expect(await screen.findByText("-25.0000")).toBeInTheDocument();
    expect(screen.getByText("75.0000")).toBeInTheDocument();
    expect(screen.getByText("10 EA")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Post revaluation" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]?.payload).toMatchObject({
      kind: "VALUE",
      qty_delta: null,
      value_delta: "-25.0000",
      reason: "Supplier credit",
    });
  });

  it("refuses a change that would take the value below zero", async () => {
    balances = ONE_WAREHOUSE_BALANCE;
    mount(revalue());
    await userEvent.type(await screen.findByLabelText(/^Change in value/), "-150");
    await userEvent.type(screen.getByLabelText(/^Reason/), "Mistake");
    await userEvent.click(screen.getByRole("button", { name: "Post revaluation" }));
    expect(
      await screen.findByText(/below zero. The most you can take off is 100.0000/),
    ).toBeInTheDocument();
    expect(sent).toHaveLength(0);
  });

  it("has nothing to revalue where there is no stock", async () => {
    mount(revalue());
    await userEvent.type(await screen.findByLabelText(/^Change in value/), "5");
    await userEvent.type(screen.getByLabelText(/^Reason/), "Freight");
    await userEvent.click(screen.getByRole("button", { name: "Post revaluation" }));
    expect(await screen.findByText("There is no stock here to revalue.")).toBeInTheDocument();
    expect(sent).toHaveLength(0);
  });
});

describe("Move stock", () => {
  const move = (onDone = vi.fn()) => (
    <MoveStockDialog
      item={ITEM}
      initialWarehouseId={MAIN_ID}
      onOpenChange={() => undefined}
      onDone={onDone}
    />
  );

  it("sends the stock into transit and says where it is", async () => {
    warehouses = [MAIN, NORTH];
    balances = ONE_WAREHOUSE_BALANCE;
    const onDone = vi.fn();
    mount(move(onDone));
    await userEvent.type(await screen.findByLabelText(/^Quantity/), "4");
    await userEvent.click(await screen.findByRole("combobox", { name: /Move to/ }));
    await userEvent.click(await screen.findByRole("option", { name: "North warehouse" }));
    expect(await screen.findByText("40.0000")).toBeInTheDocument();
    expect(screen.getByText("6 EA")).toBeInTheDocument();

    commandReply = () => succeeded({ transfer: { transfer_id: TRANSFER_ID } });
    await userEvent.click(screen.getByRole("button", { name: "Move stock" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]?.op).toBe("inventory.transfer.dispatch");
    expect(sent[0]?.payload).toMatchObject({
      item_id: ITEM_ID,
      from_warehouse_id: MAIN_ID,
      to_warehouse_id: NORTH_ID,
      qty: "4",
      book_id: BOOK,
    });
    await waitFor(() =>
      expect(onDone).toHaveBeenCalledWith(
        "4 EA of Blue widget left Main warehouse for North warehouse.",
      ),
    );
  });

  it("refuses a move to the place the stock is already in", async () => {
    warehouses = [MAIN, NORTH];
    balances = ONE_WAREHOUSE_BALANCE;
    mount(move());
    await userEvent.type(await screen.findByLabelText(/^Quantity/), "1");
    await userEvent.click(await screen.findByRole("combobox", { name: /Move to/ }));
    // The origin cannot be chosen as the destination while its location is the same.
    await userEvent.click(await screen.findByRole("option", { name: "Main warehouse" }));
    await userEvent.click(screen.getByRole("button", { name: "Move stock" }));
    expect(await screen.findByText("Choose a different place to move it to.")).toBeInTheDocument();
    expect(sent).toHaveLength(0);
  });

  it("refuses more than is available", async () => {
    warehouses = [MAIN, NORTH];
    balances = () => [balanceRow(MAIN_ID, MAIN_LOC, "10", "100.0000", "10.0000", 7, "8")];
    mount(move());
    await userEvent.type(await screen.findByLabelText(/^Quantity/), "5");
    await userEvent.click(await screen.findByRole("combobox", { name: /Move to/ }));
    await userEvent.click(await screen.findByRole("option", { name: "North warehouse" }));
    await userEvent.click(screen.getByRole("button", { name: "Move stock" }));
    expect(
      await screen.findByText("Only 2 EA is available. Lower the quantity."),
    ).toBeInTheDocument();
    expect(sent).toHaveLength(0);
  });
});

describe("Transfers in transit", () => {
  it("lists what is in transit by name and route, with Receive and Cancel transfer", async () => {
    mount(<TransfersInTransit onDone={() => undefined} />);
    const list = await screen.findByRole("list", { name: "Transfers in transit" });
    // 5 shipped less 1 received: 4 are still in transit.
    expect(within(list).getByText(/of Blue widget/)).toBeInTheDocument();
    expect(within(list).getByText("4")).toBeInTheDocument();
    expect(within(list).getByText(/In transit since/)).toBeInTheDocument();
    expect(
      within(list).getByRole("button", { name: /Receive Blue widget, .* to .*/ }),
    ).toBeInTheDocument();
    expect(document.body.textContent).not.toContain(TRANSFER_ID);
  });

  it("says so when nothing is in transit", async () => {
    transfers = [];
    mount(<TransfersInTransit onDone={() => undefined} />);
    expect(await screen.findByText(/Nothing is in transit/)).toBeInTheDocument();
  });

  it("receives part of a transfer and leaves the rest in transit", async () => {
    warehouses = [MAIN, NORTH];
    const onDone = vi.fn();
    mount(<TransfersInTransit onDone={onDone} />);
    await userEvent.click(await screen.findByRole("button", { name: /^Receive Blue widget/ }));
    const quantity = await screen.findByLabelText(/^Quantity received/);
    expect(quantity).toHaveValue("4");
    await userEvent.clear(quantity);
    await userEvent.type(quantity, "3");
    expect(await screen.findByText("1 EA")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Receive stock" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]?.op).toBe("inventory.transfer.receive");
    expect(sent[0]?.payload).toMatchObject({ transfer_id: TRANSFER_ID, qty: "3" });
    await waitFor(() => expect(onDone).toHaveBeenCalled());
  });

  it("receives all that is left without naming a quantity", async () => {
    mount(<TransfersInTransit onDone={() => undefined} />);
    await userEvent.click(await screen.findByRole("button", { name: /^Receive Blue widget/ }));
    await userEvent.click(await screen.findByRole("button", { name: "Receive stock" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]?.payload).toMatchObject({ transfer_id: TRANSFER_ID, qty: null });
  });

  it("refuses more than is in transit", async () => {
    mount(<TransfersInTransit onDone={() => undefined} />);
    await userEvent.click(await screen.findByRole("button", { name: /^Receive Blue widget/ }));
    const quantity = await screen.findByLabelText(/^Quantity received/);
    await userEvent.clear(quantity);
    await userEvent.type(quantity, "9");
    await userEvent.click(screen.getByRole("button", { name: "Receive stock" }));
    expect(await screen.findByText(/Only 4 EA is still in transit/)).toBeInTheDocument();
    expect(sent).toHaveLength(0);
  });

  it("asks before cancelling, names the transfer and what cannot be undone", async () => {
    const onDone = vi.fn();
    mount(<TransfersInTransit onDone={onDone} />);
    await userEvent.click(
      await screen.findByRole("button", { name: /^Cancel the transfer of Blue widget/ }),
    );
    const dialog = await screen.findByRole("dialog");
    expect(
      within(dialog).getByRole("heading", { name: "Cancel the transfer of Blue widget?" }),
    ).toBeInTheDocument();
    expect(within(dialog).getByText(/This cannot be undone/)).toBeInTheDocument();
    expect(sent).toHaveLength(0);

    await userEvent.click(within(dialog).getByRole("button", { name: "Keep transfer" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(sent).toHaveLength(0);

    await userEvent.click(
      await screen.findByRole("button", { name: /^Cancel the transfer of Blue widget/ }),
    );
    await userEvent.click(
      within(await screen.findByRole("dialog")).getByRole("button", { name: "Cancel transfer" }),
    );
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]?.op).toBe("inventory.transfer.cancel");
    expect(sent[0]?.payload).toMatchObject({ transfer_id: TRANSFER_ID });
    await waitFor(() => expect(onDone).toHaveBeenCalled());
  });

  it("says a refused cancel in words", async () => {
    mount(<TransfersInTransit onDone={() => undefined} />);
    await userEvent.click(
      await screen.findByRole("button", { name: /^Cancel the transfer of Blue widget/ }),
    );
    commandReply = () => refused(`command:transfer_not_in_transit:${TRANSFER_ID}:COMPLETED`);
    await userEvent.click(
      within(await screen.findByRole("dialog")).getByRole("button", { name: "Cancel transfer" }),
    );
    expect(await screen.findByText(/no longer in transit/)).toBeInTheDocument();
    expect(document.body.textContent).not.toMatch(/transfer_not_in_transit/);
  });
});
