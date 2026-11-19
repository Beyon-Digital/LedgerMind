//! Count stock: the person says what is on the shelf, the dialog shows the
//! difference against the balance it read and what that difference is worth at
//! the balance's unit cost, and `inventory.adjust` posts it against the stock
//! adjustment account. The command carries the balance version the difference
//! was computed from, so a count never applies to stock it did not see.

import { useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Field, Input, Skeleton } from "@finops/ui/primitives";

import { workspaceKeys } from "../../lib/query";
import { navigate } from "../../lib/router";
import { formatMoney, formatQty, sign } from "./decimal";
import { isStaleCount, isUnavailable, refusalSentence } from "./errors";
import {
  dateError,
  today,
  useActiveWarehouses,
  useAttempt,
  useBalanceReading,
  useMovementDefaults,
  type MovementItem,
} from "./movementData";
import {
  countOutcome,
  countShortfall,
  countedError,
  parseCounted,
  resultSentence,
  signedMoney,
  signedQty,
} from "./movementModel";
import {
  CannotMove,
  LocationField,
  MovementDialog,
  Preview,
  SetupFailed,
  WarehouseField,
} from "./MovementParts";
import { adjustStock, type StockAccount } from "./stockApi";
import { WAREHOUSES_PATH } from "./warehouses";

export function CountStockDialog({
  item,
  adjustmentFallback,
  initialWarehouseId,
  onOpenChange,
  onDone,
}: {
  item: MovementItem;
  /** The item's own stock adjustment account, used when the workspace has not
   * mapped the stock adjustment role. */
  adjustmentFallback: StockAccount | null;
  /** The warehouse to start on, when the item is held in more than one. */
  initialWarehouseId?: string | null;
  onOpenChange: (open: boolean) => void;
  onDone: (message: string) => void;
}): React.JSX.Element {
  const client = useQueryClient();
  const warehouses = useActiveWarehouses();
  const setup = useMovementDefaults();
  const [warehouseId, setWarehouseId] = useState<string | null>(initialWarehouseId ?? null);
  const [locationId, setLocationId] = useState<string | null>(null);
  const [counted, setCounted] = useState("");
  const [date, setDate] = useState(today);
  const [submitted, setSubmitted] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const attempt = useAttempt("stock-count");

  const active = warehouses.data?.items ?? [];
  const warehouse = warehouseId ?? (active.length === 1 ? (active[0]?.warehouse_id ?? null) : null);
  const balance = useBalanceReading(item.item_id, warehouse, locationId);
  const offset = setup.defaults?.accounts.stock_adjustment ?? adjustmentFallback;
  const quantity = parseCounted(counted);
  // A count cannot go below what is reserved: reserved stock cannot be counted away.
  const shortfall =
    balance.status === "ready" && quantity
      ? countShortfall(balance.reading, quantity, item.base_uom)
      : null;
  const outcome =
    balance.status === "ready" && quantity && !shortfall
      ? countOutcome(balance.reading, quantity)
      : null;
  const matches = outcome ? sign(outcome.difference) === 0 : false;

  const errors = {
    warehouse: warehouse ? null : "Choose a warehouse.",
    counted: countedError(counted) ?? shortfall,
    date: dateError(date),
  };
  const invalid = Object.values(errors).some(Boolean);
  const blocked = setup.settled && !setup.costingChosen;
  const noAccount = setup.settled && !offset;
  const noWarehouse = !warehouses.isPending && active.length === 0;

  const rows = outcome
    ? [
        {
          label: "On hand now",
          value:
            balance.status === "ready"
              ? `${formatQty(balance.reading.quantity)} ${item.base_uom}`
              : "",
        },
        { label: "You counted", value: `${formatQty(outcome.quantityAfter)} ${item.base_uom}` },
        {
          label: "Difference",
          value: matches ? "None" : `${signedQty(outcome.difference)} ${item.base_uom}`,
        },
        {
          label: "Worth",
          value: matches ? formatMoney(outcome.valueChange) : signedMoney(outcome.valueChange),
        },
      ]
    : null;
  const zeroCost =
    outcome != null &&
    balance.status === "ready" &&
    sign(outcome.difference) > 0 &&
    sign(balance.reading.unitCost) === 0;

  const save = useMutation({
    mutationFn: () => {
      if (balance.status !== "ready" || !outcome || !offset) {
        throw new Error("The count could not be prepared.");
      }
      return adjustStock(
        {
          item_id: item.item_id,
          warehouse_id: warehouse as string,
          location_id: locationId,
          kind: "QTY",
          qty_delta: formatQty(outcome.difference),
          value_delta: null,
          offset_account_number: offset.account_number,
          accounting_date: date,
          book_id: setup.bookId as string,
          reason: "Stock count",
          expected_balance_version: balance.reading.version,
        },
        attempt.key(),
      );
    },
    onSuccess: async (result) => {
      attempt.succeeded();
      await client.invalidateQueries({ queryKey: workspaceKeys.tenant() });
      onDone(resultSentence(`Counted ${item.name}`, item.base_uom, result));
      onOpenChange(false);
    },
    onError: async (reason) => {
      attempt.failed(reason);
      setError(
        isUnavailable(reason)
          ? "Some of this stock is reserved, so the count cannot be lower than the reserved quantity. The balance has been reloaded. Count at least the reserved quantity, or release a reservation first."
          : refusalSentence(reason, "The count could not be posted. Nothing was recorded."),
      );
      // A count that no longer matches the balance is recomputed from the
      // balance as it is now, so the next submit carries the new version.
      if ((isStaleCount(reason) || isUnavailable(reason)) && balance.status === "ready") {
        balance.retry();
      }
    },
  });

  return (
    <MovementDialog
      title="Count stock"
      description={`${item.name}, ${item.sku}. Enter what you counted on the shelf.`}
      formId="count-stock-form"
      submitLabel="Post count"
      pendingLabel="Posting…"
      pending={save.isPending}
      submitDisabled={
        blocked || noAccount || noWarehouse || matches || setup.failed || setup.bookId == null
      }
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
      {noAccount ? (
        <CannotMove
          message="No stock adjustment account is set for this workspace or this item, so a count has nowhere to post."
          actionLabel="Open warehouses"
          onAction={() => navigate(WAREHOUSES_PATH)}
        />
      ) : null}
      {noWarehouse ? (
        <CannotMove
          message="There is no active warehouse to count."
          actionLabel="Open warehouses"
          onAction={() => navigate(WAREHOUSES_PATH)}
        />
      ) : null}
      {warehouses.isPending ? <Skeleton className="h-10 w-full" /> : null}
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
        label={`Counted quantity (${item.base_uom})`}
        required
        help={
          offset
            ? `The difference posts to ${offset.account_number} ${offset.account_name}.`
            : undefined
        }
        error={submitted ? errors.counted : null}
      >
        {(c) => (
          <Input
            {...c}
            value={counted}
            inputMode="decimal"
            autoComplete="off"
            className="tabular-nums"
            onChange={(e) => setCounted(e.target.value)}
          />
        )}
      </Field>
      <Field label="Counted on" required error={submitted ? errors.date : null}>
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
      <Preview
        balance={balance}
        rows={rows}
        note={
          matches
            ? "The count matches the balance, so there is nothing to post."
            : zeroCost
              ? "This stock has no unit cost yet, so the count adds it at zero cost. To add stock at a price, receive it instead."
              : null
        }
      />
    </MovementDialog>
  );
}
