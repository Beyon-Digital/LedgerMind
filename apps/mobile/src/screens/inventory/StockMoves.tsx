//! Receiving, counting and moving one item's stock, and what is on its way
//! between warehouses.

import React, { useState } from "react";
import { View } from "react-native";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Button,
  CardShell,
  FormField,
  Kv,
  ListRow,
  Notice,
  TextField,
} from "@finops/ui-native";

import { CommandSheet, today } from "../../components/command-sheet";
import { DateField } from "../../components/date-field";
import { SearchPicker } from "../../components/search-picker";
import type { HeaderAction } from "../../components/shell";
import { usePrimaryBook } from "../../lib/finance";
import {
  getStockDefaults,
  listWarehouses,
  suiteKeys,
  trimZeros,
  useCan,
} from "../../lib/items";
import { stale, workspaceKeys } from "../../lib/query";
import {
  cancelTransfer,
  countStock,
  difference,
  isPositive,
  quantityOf,
  receiveStock,
  receiveTransfer,
  sendStock,
} from "../../lib/stock-moves";
import { useActiveTenant } from "../../lib/ui-hooks";
import {
  listTransfers,
  type InventoryItemRow,
  type StockBalanceRow,
} from "../../lib/workbench";
import { confirmFirst, useSalesCommand } from "../sales/parts";

type Move = "receive" | "count" | "send";

/** The item's header actions and the names its lists need. */
export function useStockMoves(balances: readonly StockBalanceRow[]) {
  const tenant = useActiveTenant();
  const can = useCan();
  const [open, setOpen] = useState<Move | null>(null);
  const warehouses = useQuery({
    queryKey: suiteKeys(tenant).warehouses(),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listWarehouses({ signal }),
  });
  const held = balances.some((row) => isPositive(row.qty_physical));
  const actions: HeaderAction[] = [];
  if (can("inventory.receipt"))
    actions.push({
      icon: "plus",
      label: "Receive stock",
      onPress: () => setOpen("receive"),
    });
  if (balances.length > 0 && can("inventory.adjust"))
    actions.push({
      icon: "tasks",
      label: "Count stock",
      onPress: () => setOpen("count"),
    });
  if (held && can("inventory.transfer.dispatch"))
    actions.push({
      icon: "send",
      label: "Move stock",
      onPress: () => setOpen("send"),
    });
  const warehouseName = (id: string) =>
    warehouses.data?.find((row) => row.warehouse_id === id)?.name ??
    "Warehouse";
  return {
    open,
    close: () => setOpen(null),
    actions,
    balances,
    warehouses: (warehouses.data ?? []).filter(
      (row) => row.lifecycle === "ACTIVE",
    ),
    warehouseName,
  };
}

type Moves = ReturnType<typeof useStockMoves>;

/** What every movement needs: the book, its accounts and a costing method. */
export function useSetup() {
  const tenant = useActiveTenant();
  const book = usePrimaryBook();
  const bookId = book.data ?? null;
  const defaults = useQuery({
    queryKey: suiteKeys(tenant).stockDefaults(bookId),
    staleTime: stale.accounts,
    enabled: bookId !== null,
    queryFn: ({ signal }) => getStockDefaults(bookId!, { signal }),
  });
  return { tenant, bookId, defaults: defaults.data ?? null };
}

function QuantityField({
  label,
  value,
  onChange,
  locked,
}: {
  label: string;
  value: string;
  onChange: (text: string) => void;
  locked: boolean;
}): React.JSX.Element {
  return (
    <FormField label={label}>
      <TextField
        accessibilityLabel={label}
        inputMode="decimal"
        editable={!locked}
        value={value}
        onChangeText={onChange}
      />
    </FormField>
  );
}

function MoveSheet({
  item,
  moves,
}: {
  item: InventoryItemRow;
  moves: Moves;
}): React.JSX.Element {
  const client = useQueryClient();
  const { tenant, bookId, defaults } = useSetup();
  const [shown, setShown] = useState<Move>("receive");
  if (moves.open && moves.open !== shown) setShown(moves.open);
  const [warehouse, setWarehouse] = useState("");
  const [target, setTarget] = useState("");
  const [balance, setBalance] = useState("");
  const [quantity, setQuantity] = useState("");
  const [cost, setCost] = useState("");
  const [date, setDate] = useState(() => today());

  const only = moves.warehouses.length === 1 ? moves.warehouses[0] : null;
  const into = warehouse || only?.warehouse_id || "";
  const keyOf = (row: StockBalanceRow) =>
    `${row.warehouse_id}:${row.location_id ?? ""}`;
  const counted =
    moves.balances.find((row) => keyOf(row) === balance) ??
    (moves.balances.length === 1 ? moves.balances[0] : undefined);
  const from =
    moves.balances.length === 1 ? moves.balances[0]!.warehouse_id : warehouse;

  const qty = quantityOf(quantity);
  const unitCost = quantityOf(cost);
  const change = counted && qty ? difference(qty, counted.qty_physical) : null;
  // Received stock is credited to goods not yet invoiced, a count to the stock
  // adjustment account. The app never guesses an account that is not set.
  const received = defaults?.accounts.grni ?? null;
  const adjustment = defaults?.accounts.stock_adjustment ?? null;
  const missing = !defaults
    ? null
    : !defaults.costing_policy
      ? "Choose a costing method in Warehouses first."
      : shown === "receive" && !received
        ? "No account is set for goods received. Set it on the web."
        : shown === "count" && !adjustment
          ? "No stock adjustment account is set. Set it on the web."
          : null;

  const command = useSalesCommand<unknown>({
    prefix: `stock-${shown}`,
    run: (key) =>
      shown === "receive"
        ? receiveStock(
            {
              item_id: item.item_id,
              warehouse_id: into,
              qty: qty!,
              unit_cost: unitCost!,
              offset_account_number: received!.account_number,
              accounting_date: date,
              book_id: bookId!,
            },
            key,
          )
        : shown === "count"
          ? countStock(
              {
                item_id: item.item_id,
                warehouse_id: counted!.warehouse_id,
                location_id: counted!.location_id,
                qty_delta: change!,
                offset_account_number: adjustment!.account_number,
                accounting_date: date,
                book_id: bookId!,
                expected_balance_version: counted!.row_version,
              },
              key,
            )
          : sendStock(
              {
                item_id: item.item_id,
                from_warehouse_id: from,
                to_warehouse_id: target,
                qty: qty!,
                dispatch_date: date,
                book_id: bookId!,
              },
              key,
            ),
    fallback: "The stock was not changed.",
    success: {
      receive: "Stock received",
      count: "Count posted",
      send: "Stock sent",
    }[shown],
    onDone: () => {
      setQuantity("");
      setCost("");
      moves.close();
      return client.invalidateQueries({
        queryKey: workspaceKeys.tenant(tenant),
      });
    },
  });

  const amount = qty !== null && isPositive(qty);
  const ready =
    bookId !== null &&
    defaults !== null &&
    missing === null &&
    (shown === "receive"
      ? amount && unitCost !== null && into !== ""
      : shown === "count"
        ? change !== null && change !== "0"
        : amount && from !== "" && target !== "" && target !== from);

  const options = moves.warehouses.map((row) => ({
    value: row.warehouse_id,
    label: row.name,
    subtitle: row.code,
  }));
  return (
    <CommandSheet
      open={moves.open !== null}
      title={
        {
          receive: `Receive ${item.name}`,
          count: `Count ${item.name}`,
          send: `Move ${item.name}`,
        }[shown]
      }
      confirm={{ receive: "Receive", count: "Post count", send: "Send" }[shown]}
      command={command}
      ready={ready}
      onClose={moves.close}
    >
      {(locked) => (
        <>
          {missing ? <Notice tone="warning">{missing}</Notice> : null}
          {shown === "receive" && !only ? (
            <SearchPicker
              label="Warehouse"
              placeholder="Choose a warehouse"
              value={warehouse}
              options={options}
              onChange={setWarehouse}
            />
          ) : null}
          {shown === "count" && moves.balances.length > 1 ? (
            <SearchPicker
              label="Where"
              placeholder="Choose what you counted"
              value={balance}
              options={moves.balances.map((row) => ({
                value: keyOf(row),
                label: moves.warehouseName(row.warehouse_id),
                subtitle: `${trimZeros(row.qty_physical)} ${item.base_uom}`,
              }))}
              onChange={setBalance}
            />
          ) : null}
          {shown === "send" ? (
            <>
              {moves.balances.length > 1 ? (
                <SearchPicker
                  label="From"
                  placeholder="Choose a warehouse"
                  value={warehouse}
                  options={options.filter((option) =>
                    moves.balances.some(
                      (row) => row.warehouse_id === option.value,
                    ),
                  )}
                  onChange={setWarehouse}
                />
              ) : null}
              <SearchPicker
                label="To"
                placeholder="Choose a warehouse"
                value={target}
                options={options.filter((option) => option.value !== from)}
                onChange={setTarget}
              />
            </>
          ) : null}
          <QuantityField
            label={
              shown === "count"
                ? `Counted (${item.base_uom})`
                : `Quantity (${item.base_uom})`
            }
            value={quantity}
            onChange={setQuantity}
            locked={locked}
          />
          {shown === "receive" ? (
            <QuantityField
              label="Cost of one"
              value={cost}
              onChange={setCost}
              locked={locked}
            />
          ) : null}
          {shown === "count" && counted ? (
            <View>
              <Kv
                label="On hand now"
                value={`${trimZeros(counted.qty_physical)} ${item.base_uom}`}
              />
              {change !== null ? (
                <Kv
                  label="Difference"
                  value={
                    change === "0"
                      ? "None"
                      : `${change.startsWith("-") ? "" : "+"}${change} ${item.base_uom}`
                  }
                />
              ) : null}
            </View>
          ) : null}
          <FormField label="Date">
            <DateField
              label="Date"
              value={date}
              onChange={setDate}
              disabled={locked}
            />
          </FormField>
        </>
      )}
    </CommandSheet>
  );
}

/** What has left one warehouse and not arrived at the other. */
function InTransit({
  item,
  moves,
}: {
  item: InventoryItemRow;
  moves: Moves;
}): React.JSX.Element | null {
  const client = useQueryClient();
  const { tenant, bookId } = useSetup();
  const can = useCan();
  const [acting, setActing] = useState<{
    id: string;
    step: "receive" | "cancel";
  } | null>(null);
  const transfers = useQuery({
    queryKey: [...workspaceKeys.ledger(tenant), "inv-transfers", item.item_id],
    staleTime: stale.overview,
    queryFn: ({ signal }) =>
      listTransfers({ item_id: item.item_id, limit: 50 }, { signal }),
  });
  const command = useSalesCommand<unknown>({
    prefix: `transfer-${acting?.step ?? "receive"}`,
    run: (key) =>
      (acting!.step === "receive" ? receiveTransfer : cancelTransfer)(
        acting!.id,
        today(),
        bookId,
        key,
      ),
    fallback: "The transfer was not changed.",
    success:
      acting?.step === "cancel" ? "Transfer cancelled" : "Stock received",
    onDone: () => {
      setActing(null);
      return client.invalidateQueries({
        queryKey: workspaceKeys.tenant(tenant),
      });
    },
  });
  const waiting = (transfers.data?.items ?? [])
    .map((row) => ({
      row,
      left: difference(
        difference(row.qty_shipped, row.qty_received),
        row.qty_returned,
      ),
    }))
    .filter(({ left }) => isPositive(left));
  if (waiting.length === 0) return null;
  const begin = (id: string, step: "receive" | "cancel", words: string) => {
    setActing({ id, step });
    confirmFirst(words, step === "receive" ? "Receive" : "Send back", () =>
      command.start(),
    );
  };
  return (
    <CardShell icon="send" title="In transit">
      {command.error ? (
        <Notice tone={command.unknown ? "warning" : "danger"}>
          {command.error}
        </Notice>
      ) : null}
      {waiting.map(({ row, left }) => {
        const what = `${left} ${item.base_uom}`;
        const to = moves.warehouseName(row.to_warehouse_id);
        const from = moves.warehouseName(row.from_warehouse_id);
        const busy = command.pending && acting?.id === row.transfer_id;
        return (
          <View key={row.transfer_id}>
            <ListRow title={`${from} to ${to}`} amount={what} />
            <View style={{ flexDirection: "row", gap: 10 }}>
              {can("inventory.transfer.receive") ? (
                <Button
                  size="sm"
                  variant="secondary"
                  loading={busy && acting?.step === "receive"}
                  disabled={command.pending}
                  onPress={() =>
                    begin(
                      row.transfer_id,
                      "receive",
                      `Receive ${what} at ${to}?`,
                    )
                  }
                >
                  Receive
                </Button>
              ) : null}
              {can("inventory.transfer.cancel") ? (
                <Button
                  size="sm"
                  variant="ghost"
                  loading={busy && acting?.step === "cancel"}
                  disabled={command.pending}
                  onPress={() =>
                    begin(
                      row.transfer_id,
                      "cancel",
                      `Send ${what} back to ${from}?`,
                    )
                  }
                >
                  Send back
                </Button>
              ) : null}
            </View>
          </View>
        );
      })}
    </CardShell>
  );
}

export function StockMoves({
  item,
  moves,
}: {
  item: InventoryItemRow;
  moves: Moves;
}): React.JSX.Element {
  return (
    <>
      <InTransit item={item} moves={moves} />
      <MoveSheet item={item} moves={moves} />
    </>
  );
}
