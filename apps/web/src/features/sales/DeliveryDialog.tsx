//! Deliver goods against a confirmed order: the date, the warehouse the goods
//! leave from and the quantity of each line. In the same action each stock line is
//! issued from the warehouse at its cost and cost of goods sold is posted dated the
//! delivery date. A line whose item is not tracked in stock is delivered as
//! quantity only. When stock for the order is reserved at another place, the form
//! asks in plain words what should happen to the reservation before it sends.

import { useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Field, Input, Skeleton } from "@finops/ui/primitives";

import { workspaceKeys } from "../../lib/query";
import { navigate } from "../../lib/router";
import { formatQty } from "../inventory/decimal";
import {
  dateError,
  today,
  useActiveWarehouses,
  useAttempt,
  useMovementDefaults,
  useWarehouseLocations,
} from "../inventory/movementData";
import {
  CannotMove,
  LocationField,
  MovementDialog,
  PreviewPanel,
  SetupFailed,
  WarehouseField,
} from "../inventory/MovementParts";
import { WAREHOUSES_PATH } from "../inventory/warehouses";
import { QuantityBoxes } from "./DeliveryParts";
import { isReservationMismatch, salesRefusal } from "./errors";
import { recordDelivery, type SalesLineRow, type SalesOrderRow } from "./salesApi";
import {
  chosenRows,
  deliveredSentence,
  deliveryChecks,
  deliveryLines,
  deliveryRows,
  isStockLine,
  orderName,
  reservedIn,
  DELIVERY_REF_MAX,
  type Entries,
  type Resolution,
} from "./salesModel";

type OrderRef = Pick<
  SalesOrderRow,
  | "sales_order_id"
  | "order_number"
  | "order_ref"
  | "customer_name"
  | "book_id"
  | "warehouse_id"
  | "warehouse_name"
>;

export function DeliveryDialog({
  order,
  lines,
  onOpenChange,
  onDone,
}: {
  order: OrderRef;
  lines: readonly SalesLineRow[];
  onOpenChange: (open: boolean) => void;
  onDone: (message: string) => void;
}): React.JSX.Element {
  const client = useQueryClient();
  const rows = deliveryRows(lines);
  const warehouses = useActiveWarehouses();
  const setup = useMovementDefaults();
  const [reference, setReference] = useState("");
  const [date, setDate] = useState(today);
  const [entries, setEntries] = useState<Entries>(() =>
    // Every line starts at what is still to deliver: the usual delivery is all of it.
    Object.fromEntries(rows.map((row) => [row.id, formatQty(row.ceiling)])),
  );
  const [warehouseId, setWarehouseId] = useState<string | null>(null);
  const [locationId, setLocationId] = useState<string | null>(null);
  const [resolution, setResolution] = useState<Resolution | null>(null);
  /** The server refused a delivery for a reservation held at another place. */
  const [serverMismatch, setServerMismatch] = useState(false);
  const [submitted, setSubmitted] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const attempt = useAttempt("so-deliver");

  const active = warehouses.data?.items ?? [];
  // The order's own warehouse is where its stock is held, so it is the one to
  // deliver from unless the person chooses another.
  const preferred = active.find((w) => w.warehouse_id === order.warehouse_id)?.warehouse_id ?? null;
  const warehouse =
    warehouseId ?? preferred ?? (active.length === 1 ? (active[0]?.warehouse_id ?? null) : null);
  const locations = useWarehouseLocations(warehouse);
  const defaultLocation =
    (locations.data?.items ?? []).find((l) => l.is_default)?.location_id ?? null;

  const chosen = chosenRows(rows, entries);
  const reserved = reservedIn(lines, entries);
  const stockChosen = chosen.filter(({ row }) => {
    const line = lines.find((l) => l.sales_line_id === row.id);
    return line ? isStockLine(line) : false;
  });
  const needsStock = stockChosen.length > 0;
  const away =
    reserved.length > 0 &&
    order.warehouse_id !== null &&
    (warehouse !== order.warehouse_id || (locationId !== null && locationId !== defaultLocation));
  const mismatch = away || serverMismatch;
  const showChoice = mismatch || resolution !== null;
  const reservedAt = order.warehouse_name ?? "the reserved warehouse";

  const checks = deliveryChecks({
    reference,
    warehouse,
    needsWarehouse: true,
    rows,
    entries,
    mismatch,
    resolution,
  });
  const problems = [
    checks.reference,
    checks.warehouse,
    checks.resolution,
    checks.quantities,
    checks.lines,
    dateError(date),
  ].filter(Boolean);
  const blocked = needsStock && setup.settled && !setup.costingChosen;
  const noWarehouse = !warehouses.isPending && active.length === 0;
  const name = orderName(order);

  const save = useMutation({
    mutationFn: () =>
      recordDelivery(
        {
          sales_order_id: order.sales_order_id,
          book_id: order.book_id,
          delivery_ref: reference.trim() || null,
          delivery_date: date,
          warehouse_id: warehouse as string,
          release_reservations: resolution === "release",
          lines: deliveryLines(chosen, lines, locationId),
        },
        attempt.key(),
      ),
    onSuccess: async (result) => {
      attempt.succeeded();
      await client.invalidateQueries({ queryKey: workspaceKeys.tenant() });
      onDone(deliveredSentence(result, "delivery"));
      onOpenChange(false);
    },
    onError: (reason) => {
      attempt.failed(reason);
      if (isReservationMismatch(reason)) setServerMismatch(true);
      setError(salesRefusal(reason, "The goods could not be delivered. Nothing was recorded."));
    },
  });

  const chooseWarehouse = (id: string) => {
    setWarehouseId(id);
    setLocationId(null);
    setResolution(null);
    setServerMismatch(false);
  };

  return (
    <MovementDialog
      title="Deliver goods"
      description={`Against ${name}. Stock lines leave a warehouse at cost; other lines are delivered as quantity only.`}
      formId="deliver-goods-form"
      submitLabel="Deliver goods"
      pendingLabel="Delivering…"
      pending={save.isPending}
      submitDisabled={blocked || noWarehouse || setup.failed}
      locked={attempt.unconfirmed}
      onOpenChange={attempt.close(onOpenChange)}
      error={error}
      onSubmit={() => {
        setSubmitted(true);
        setError(null);
        if (attempt.unconfirmed || problems.length === 0) save.mutate();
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
          message="There is no active warehouse to deliver from."
          actionLabel="Open warehouses"
          onAction={() => navigate(WAREHOUSES_PATH)}
        />
      ) : null}
      {warehouses.isPending ? <Skeleton className="h-10 w-full" /> : null}
      <Field
        label="Delivery note reference"
        help="Optional. Left empty, the delivery is numbered after the order."
        error={submitted ? checks.reference : null}
      >
        {(c) => (
          <Input
            {...c}
            value={reference}
            maxLength={DELIVERY_REF_MAX}
            autoComplete="off"
            onChange={(e) => setReference(e.target.value)}
          />
        )}
      </Field>
      <Field label="Delivered on" required error={submitted ? dateError(date) : null}>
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
      <QuantityBoxes
        rows={rows}
        entries={entries}
        showErrors={submitted}
        onChange={(id, text) => setEntries((current) => ({ ...current, [id]: text }))}
      />
      {submitted && checks.quantities ? (
        <p role="alert" className="m-0 text-sm text-danger">
          {checks.quantities}
        </p>
      ) : null}
      {submitted && checks.lines ? (
        <p role="alert" className="m-0 text-sm text-danger">
          {checks.lines}
        </p>
      ) : null}
      <WarehouseField
        label="Deliver from"
        warehouses={active}
        value={warehouse}
        onChange={chooseWarehouse}
        error={submitted ? checks.warehouse : null}
      />
      {needsStock ? (
        <LocationField
          warehouseId={warehouse}
          value={locationId}
          onChange={(id) => {
            setLocationId(id);
            setResolution(null);
            setServerMismatch(false);
          }}
        />
      ) : null}
      {showChoice ? (
        <fieldset className="m-0 flex min-w-0 flex-col gap-2 border-0 p-0">
          <legend className="mb-1 text-sm font-medium text-text">
            Stock for this order is reserved at {reservedAt}
          </legend>
          <p className="m-0 text-sm text-text-2">
            You are delivering from somewhere else. Choose what happens to the reservation.
          </p>
          <label className="flex cursor-pointer items-start gap-3 rounded-md border border-border p-3 has-[:checked]:border-accent">
            <input
              type="radio"
              name="reservation"
              value="reserved"
              className="mt-1 accent-accent"
              checked={resolution === "reserved"}
              onChange={() => {
                setResolution("reserved");
                setServerMismatch(false);
                setWarehouseId(order.warehouse_id);
                setLocationId(null);
              }}
            />
            <span className="flex flex-col">
              <span className="text-sm font-medium text-text">Deliver from {reservedAt}</span>
              <span className="text-sm text-text-2">
                The goods leave from where they are held, and the reservation is used up.
              </span>
            </span>
          </label>
          <label className="flex cursor-pointer items-start gap-3 rounded-md border border-border p-3 has-[:checked]:border-accent">
            <input
              type="radio"
              name="reservation"
              value="release"
              className="mt-1 accent-accent"
              checked={resolution === "release"}
              onChange={() => {
                setResolution("release");
                setServerMismatch(false);
              }}
            />
            <span className="flex flex-col">
              <span className="text-sm font-medium text-text">
                Release the reservation and deliver from here
              </span>
              <span className="text-sm text-text-2">
                The reserved stock is freed for other orders, and this delivery takes unreserved
                stock from the warehouse above.
              </span>
            </span>
          </label>
          {submitted && checks.resolution ? (
            <p role="alert" className="m-0 text-sm text-danger">
              {checks.resolution}
            </p>
          ) : null}
        </fieldset>
      ) : null}
      {chosen.length > 0 ? (
        <PreviewPanel
          rows={[
            { label: "Lines delivered", value: String(chosen.length) },
            { label: "Leaving stock", value: String(stockChosen.length) },
            { label: "Quantity only", value: String(chosen.length - stockChosen.length) },
          ]}
          note={
            needsStock
              ? `Stock leaves at its current cost. Cost of goods sold is posted on ${date}.`
              : null
          }
        />
      ) : null}
    </MovementDialog>
  );
}
