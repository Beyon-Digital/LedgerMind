//! Move stock between warehouses: `inventory.transfer.dispatch`. The stock
//! leaves the origin at once and waits in transit until it is received at the
//! destination or cancelled back. The dialog shows what leaves, what it is
//! worth, and what is left at the origin.

import { useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { EntityPicker, Field, Input, Skeleton } from "@finops/ui/primitives";

import { workspaceKeys } from "../../lib/query";
import { navigate } from "../../lib/router";
import { formatMoney, formatQty, negate } from "./decimal";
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
import { outflowOutcome, outflowShortfall, parseQuantity, quantityError } from "./movementModel";
import {
  CannotMove,
  LocationField,
  MovementDialog,
  Preview,
  SetupFailed,
  WarehouseField,
} from "./MovementParts";
import { dispatchTransfer } from "./stockApi";
import { WAREHOUSES_PATH } from "./warehouses";

export function MoveStockDialog({
  item,
  initialWarehouseId,
  onOpenChange,
  onDone,
}: {
  /** The item being moved, or `null` to pick one in the dialog. */
  item: MovementItem | null;
  initialWarehouseId?: string | null;
  onOpenChange: (open: boolean) => void;
  onDone: (message: string) => void;
}): React.JSX.Element {
  const client = useQueryClient();
  const warehouses = useActiveWarehouses();
  const setup = useMovementDefaults();
  const [picked, setPicked] = useState<ItemChoice | null>(null);
  const [fromId, setFromId] = useState<string | null>(initialWarehouseId ?? null);
  const [fromLocation, setFromLocation] = useState<string | null>(null);
  const [toId, setToId] = useState<string | null>(null);
  const [toLocation, setToLocation] = useState<string | null>(null);
  const [qty, setQty] = useState("");
  const [date, setDate] = useState(today);
  const [submitted, setSubmitted] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const attempt = useAttempt("stock-move");

  const chosen: MovementItem | null =
    item ??
    (picked
      ? { item_id: picked.id, sku: picked.sku, name: picked.label, base_uom: picked.baseUom }
      : null);
  const active = warehouses.data?.items ?? [];
  const from = fromId ?? (active.length === 1 ? (active[0]?.warehouse_id ?? null) : null);
  const balance = useBalanceReading(chosen?.item_id ?? null, from, fromLocation);
  const quantity = parseQuantity(qty);
  const unit = chosen?.base_uom ?? "";
  const nameOf = (id: string | null) => active.find((w) => w.warehouse_id === id)?.name ?? "";

  // The same warehouse is a valid destination only when a different location
  // is chosen; the server refuses a move to the very same place.
  const samePlace = from != null && from === toId && fromLocation === toLocation;
  const shortfall =
    balance.status === "ready" && quantity && chosen
      ? outflowShortfall(balance.reading, quantity, unit)
      : null;

  const errors = {
    item: chosen ? null : "Choose an item.",
    from: from ? null : "Choose where the stock is now.",
    to: toId
      ? samePlace
        ? "Choose a different place to move it to."
        : null
      : "Choose where it goes.",
    qty: quantityError(qty) ?? shortfall,
    date: dateError(date),
  };
  const invalid = Object.values(errors).some(Boolean);
  const blocked = setup.settled && !setup.costingChosen;
  const noWarehouse = !warehouses.isPending && active.length === 0;

  const rows =
    balance.status === "ready" && quantity && !shortfall
      ? (() => {
          const out = outflowOutcome(balance.reading, quantity);
          return [
            { label: "Leaves with it", value: formatMoney(negate(out.valueChange)) },
            {
              label: from ? `Left in ${nameOf(from)}` : "Left behind",
              value: `${formatQty(out.quantityAfter)} ${unit}`,
            },
          ];
        })()
      : null;

  const save = useMutation({
    mutationFn: () =>
      dispatchTransfer(
        {
          item_id: (chosen as MovementItem).item_id,
          from_warehouse_id: from as string,
          from_location_id: fromLocation,
          to_warehouse_id: toId as string,
          to_location_id: toLocation,
          qty: formatQty(quantity as NonNullable<typeof quantity>),
          dispatch_date: date,
          book_id: setup.bookId as string,
        },
        attempt.key(),
      ),
    onSuccess: async () => {
      attempt.succeeded();
      await client.invalidateQueries({ queryKey: workspaceKeys.tenant() });
      onDone(
        `${formatQty(quantity as NonNullable<typeof quantity>)} ${unit} of ${(chosen as MovementItem).name} left ${nameOf(from)} for ${nameOf(toId)}. It is in transit until it is received.`,
      );
      onOpenChange(false);
    },
    onError: (reason) => {
      attempt.failed(reason);
      setError(refusalSentence(reason, "The stock could not be moved. Nothing was recorded."));
    },
  });

  return (
    <MovementDialog
      title="Move stock"
      description={
        item
          ? `${item.name}, ${item.sku}. It stays in transit until the other warehouse receives it.`
          : "The stock stays in transit until the other warehouse receives it."
      }
      formId="move-stock-form"
      submitLabel="Move stock"
      pendingLabel="Moving…"
      pending={save.isPending}
      submitDisabled={blocked || noWarehouse || setup.failed || setup.bookId == null}
      locked={attempt.unconfirmed}
      onOpenChange={attempt.close(onOpenChange)}
      error={error}
      onSubmit={() => {
        setSubmitted(true);
        setError(null);
        if ((attempt.unconfirmed || (!invalid && balance.status === "ready")) && setup.bookId) {
          save.mutate();
        }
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
          message="There is no active warehouse to move stock between."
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
        label="Move from"
        warehouses={active}
        value={from}
        onChange={(id) => {
          setFromId(id);
          setFromLocation(null);
        }}
        error={submitted ? errors.from : null}
      />
      <LocationField
        label="From location"
        warehouseId={from}
        value={fromLocation}
        onChange={setFromLocation}
      />
      <WarehouseField
        label="Move to"
        warehouses={active}
        value={toId}
        onChange={(id) => {
          setToId(id);
          setToLocation(null);
        }}
        error={submitted ? errors.to : null}
      />
      <LocationField
        label="To location"
        warehouseId={toId}
        value={toLocation}
        onChange={setToLocation}
      />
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
      <Field label="Moved on" required error={submitted ? errors.date : null}>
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
