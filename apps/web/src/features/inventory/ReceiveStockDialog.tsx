//! Receive stock with no purchase order: opening stock or a manual receipt.
//! Takes item, warehouse, location, quantity, the cost of one unit and the
//! account that is credited, shows what the receipt adds and what is on hand
//! afterwards, and runs `inventory.receipt`.

import { useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { EntityPicker, Field, Input, Skeleton } from "@finops/ui/primitives";

import { workspaceKeys } from "../../lib/query";
import { navigate } from "../../lib/router";
import { accountChoice, type AccountChoice } from "../items/StockTracking";
import { formatMoney, formatQty } from "./decimal";
import { refusalSentence } from "./errors";
import { searchItemChoices, type ItemChoice } from "./items";
import {
  dateError,
  today,
  useActiveWarehouses,
  useBalanceReading,
  useAttempt,
  useMovementDefaults,
  type MovementItem,
} from "./movementData";
import {
  parseQuantity,
  parseUnitCost,
  quantityError,
  receiptOutcome,
  resultSentence,
  unitCostError,
} from "./movementModel";
import {
  AccountField,
  CannotMove,
  LocationField,
  MovementDialog,
  Preview,
  SetupFailed,
  WarehouseField,
} from "./MovementParts";
import { receiveStock } from "./stockApi";
import { WAREHOUSES_PATH } from "./warehouses";

export function ReceiveStockDialog({
  item,
  onOpenChange,
  onDone,
}: {
  /** The item being received, or `null` to pick one in the dialog. */
  item: MovementItem | null;
  onOpenChange: (open: boolean) => void;
  onDone: (message: string) => void;
}): React.JSX.Element {
  const client = useQueryClient();
  const warehouses = useActiveWarehouses();
  const setup = useMovementDefaults();
  const [picked, setPicked] = useState<ItemChoice | null>(null);
  const [warehouseId, setWarehouseId] = useState<string | null>(null);
  const [locationId, setLocationId] = useState<string | null>(null);
  const [qty, setQty] = useState("");
  const [unitCost, setUnitCost] = useState("");
  // `undefined` is untouched, so the account role's default shows.
  const [account, setAccount] = useState<AccountChoice | null | undefined>(undefined);
  const [date, setDate] = useState(today);
  const [submitted, setSubmitted] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const attempt = useAttempt("stock-receipt");

  const chosen: MovementItem | null =
    item ??
    (picked
      ? { item_id: picked.id, sku: picked.sku, name: picked.label, base_uom: picked.baseUom }
      : null);
  const active = warehouses.data?.items ?? [];
  const warehouse = warehouseId ?? (active.length === 1 ? (active[0]?.warehouse_id ?? null) : null);
  const resolvedAccount =
    account !== undefined ? account : accountChoice(setup.defaults?.accounts.grni);
  const balance = useBalanceReading(chosen?.item_id ?? null, warehouse, locationId);

  const errors = {
    item: chosen ? null : "Choose an item.",
    warehouse: warehouse ? null : "Choose a warehouse.",
    qty: quantityError(qty),
    unitCost: unitCostError(unitCost),
    account: resolvedAccount ? null : "Choose an account.",
    date: dateError(date),
  };
  const invalid = Object.values(errors).some(Boolean);
  const quantity = parseQuantity(qty);
  const cost = parseUnitCost(unitCost);
  const unit = chosen?.base_uom ?? "";

  const rows =
    balance.status === "ready" && quantity && cost
      ? (() => {
          const out = receiptOutcome(balance.reading, quantity, cost);
          return [
            { label: "Adds to stock", value: formatMoney(out.valueChange) },
            { label: "On hand after", value: `${formatQty(out.quantityAfter)} ${unit}` },
            { label: "Stock value after", value: formatMoney(out.valueAfter) },
          ];
        })()
      : null;

  const blocked = setup.settled && !setup.costingChosen;
  const noWarehouse = !warehouses.isPending && active.length === 0;

  const save = useMutation({
    mutationFn: () =>
      receiveStock(
        {
          item_id: (chosen as MovementItem).item_id,
          warehouse_id: warehouse as string,
          location_id: locationId,
          qty: formatQty(quantity as NonNullable<typeof quantity>),
          unit_cost: formatMoney(cost as NonNullable<typeof cost>),
          offset_account_number: (resolvedAccount as AccountChoice).number,
          accounting_date: date,
          book_id: setup.bookId as string,
        },
        attempt.key(),
      ),
    onSuccess: async (result) => {
      attempt.succeeded();
      await client.invalidateQueries({ queryKey: workspaceKeys.tenant() });
      onDone(
        resultSentence(
          `Received ${formatQty(quantity as NonNullable<typeof quantity>)} ${unit} of ${(chosen as MovementItem).name}`,
          unit,
          result,
        ),
      );
      onOpenChange(false);
    },
    onError: (reason) => {
      attempt.failed(reason);
      setError(refusalSentence(reason, "The stock could not be received. Nothing was recorded."));
    },
  });

  return (
    <MovementDialog
      title="Receive stock"
      description={
        item
          ? `${item.name}, ${item.sku}. For stock that arrives without a purchase order.`
          : "For stock that arrives without a purchase order, such as opening stock."
      }
      formId="receive-stock-form"
      submitLabel="Receive stock"
      pendingLabel="Receiving…"
      pending={save.isPending}
      submitDisabled={blocked || noWarehouse || setup.failed || setup.bookId == null}
      locked={attempt.unconfirmed}
      onOpenChange={attempt.close(onOpenChange)}
      error={error}
      onSubmit={() => {
        setSubmitted(true);
        setError(null);
        if ((attempt.unconfirmed || !invalid) && setup.bookId) save.mutate();
      }}
    >
      {setup.failed ? <SetupFailed onRetry={setup.retry} /> : null}
      {blocked ? (
        <CannotMove
          message="Stock cannot move until you choose how it is valued."
          actionLabel="Open warehouses"
          onAction={() => navigate(WAREHOUSES_PATH)}
        />
      ) : null}
      {noWarehouse ? (
        <CannotMove
          message="There is no active warehouse to receive stock into."
          actionLabel="Open warehouses"
          onAction={() => navigate(WAREHOUSES_PATH)}
        />
      ) : null}
      {warehouses.isPending ? <Skeleton className="h-10 w-full" /> : null}
      {!item ? (
        <Field label="Item" required error={submitted ? errors.item : null}>
          {(c) => (
            <EntityPicker<ItemChoice>
              id={c.id}
              aria-describedby={c["aria-describedby"]}
              invalid={c.invalid}
              value={picked}
              onChange={setPicked}
              search={searchItemChoices}
              placeholder="Choose an item"
              searchPlaceholder="Search by name or SKU"
              emptyText="No items match"
            />
          )}
        </Field>
      ) : null}
      <WarehouseField
        label="Warehouse"
        warehouses={active}
        value={warehouse}
        onChange={(id) => {
          setWarehouseId(id);
          setLocationId(null);
        }}
        error={submitted ? errors.warehouse : null}
      />
      <LocationField warehouseId={warehouse} value={locationId} onChange={setLocationId} />
      <Field
        label={unit ? `Quantity (${unit})` : "Quantity"}
        required
        error={submitted ? errors.qty : null}
      >
        {(c) => (
          <Input
            {...c}
            value={qty}
            inputMode="decimal"
            autoComplete="off"
            className="tabular-nums"
            onChange={(e) => setQty(e.target.value)}
          />
        )}
      </Field>
      <Field
        label={unit ? `Cost of one ${unit}` : "Cost of one unit"}
        required
        help="In your accounting currency."
        error={submitted ? errors.unitCost : null}
      >
        {(c) => (
          <Input
            {...c}
            value={unitCost}
            inputMode="decimal"
            autoComplete="off"
            className="tabular-nums"
            onChange={(e) => setUnitCost(e.target.value)}
          />
        )}
      </Field>
      <AccountField
        label="Credit account"
        help={
          setup.defaults?.accounts.grni && account === undefined
            ? "Filled in from your goods received not invoiced account. Change it for opening stock."
            : "The account the value of this stock is credited to."
        }
        bookId={setup.bookId}
        value={resolvedAccount}
        onChange={setAccount}
        error={submitted ? errors.account : null}
      />
      <Field label="Received on" required error={submitted ? errors.date : null}>
        {(c) => (
          <Input
            {...c}
            type="date"
            value={date}
            className="tabular-nums"
            onChange={(e) => setDate(e.target.value)}
          />
        )}
      </Field>
      <Preview balance={balance} rows={rows} />
    </MovementDialog>
  );
}
