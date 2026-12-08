//! Goods out of a sales order and back again, as sheets over it. Both move
//! stock and post cost of goods sold in one command. A return cannot be undone,
//! so it asks first.

import React, { useState } from "react";
import { useRouter } from "expo-router";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { formatAmount } from "@finops/api-client";
import {
  Button,
  Choice,
  Notice,
  RowSkeleton,
  TextField,
} from "@finops/ui-native";

import { DateField } from "../../components/date-field";
import { SearchPicker } from "../../components/search-picker";
import { Sheet } from "../../components/sheet";
import { useBaseCurrency } from "../../lib/base-currency";
import {
  getStockDefaults,
  listLocations,
  listWarehouses,
  suiteKeys,
} from "../../lib/items";
import { formatQty } from "../../lib/purchase-orders";
import { stale, workspaceKeys } from "../../lib/query";
import {
  getDelivery,
  hasQuantity,
  salesOrderKeys,
  type Delivery,
  type SalesOrderDetail,
} from "../../lib/sales";
import {
  chosenQuantities,
  deliveredSentence,
  deliveryRows,
  quantityError,
  recordDelivery,
  returnDelivery,
  returnRows,
  type DeliveryResult,
  type QuantityRow,
} from "../../lib/sales-order-form";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import { todayIsoDate } from "../money/model";
import { Field } from "../purchases/shared";
import { confirmFirst, useSalesCommand } from "./parts";

function Quantities({
  rows,
  entries,
  over,
  locked,
  show,
  onChange,
}: {
  rows: QuantityRow[];
  entries: Record<string, string>;
  over: string;
  locked: boolean;
  show: boolean;
  onChange: (id: string, text: string) => void;
}): React.JSX.Element {
  return (
    <>
      {rows.map((row) => {
        const label = `${row.label}${row.unit ? ` (${row.unit})` : ""}`;
        const text = entries[row.id] ?? "";
        return (
          <Field
            key={row.id}
            label={label}
            disabled={locked}
            error={show ? quantityError(text, row, over) : null}
          >
            <TextField
              accessibilityLabel={label}
              inputMode="decimal"
              editable={!locked}
              placeholder={`Up to ${formatQty(row.ceiling)}`}
              value={text}
              onChangeText={(next) => onChange(row.id, next)}
            />
          </Field>
        );
      })}
    </>
  );
}

/** Records, refreshes what the workspace shows and words what happened. */
function useGoods(
  prefix: string,
  kind: "delivery" | "return",
  run: (key: string) => Promise<DeliveryResult>,
  onClose: () => void,
  onDone: (message: string) => void,
) {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const base = useBaseCurrency();
  return useSalesCommand({
    prefix,
    run,
    fallback:
      kind === "delivery"
        ? "The goods could not be delivered. Nothing was recorded."
        : "The return could not be recorded. Nothing was recorded.",
    success: kind === "delivery" ? "Goods delivered" : "Goods returned",
    onDone: async (result) => {
      await client.invalidateQueries({
        queryKey: workspaceKeys.tenant(tenant),
      });
      onDone(
        deliveredSentence(result, kind, (amount) => formatAmount(amount, base)),
      );
      onClose();
    },
  });
}

function Buttons({
  label,
  command,
  disabled,
  onClose,
  onPress,
}: {
  label: string;
  command: { pending: boolean; unknown: boolean };
  disabled: boolean;
  onClose: () => void;
  onPress: () => void;
}): React.JSX.Element {
  return (
    <>
      <Button variant="ghost" onPress={onClose}>
        Cancel
      </Button>
      <Button
        loading={command.pending}
        disabled={command.pending || disabled}
        onPress={onPress}
      >
        {command.unknown ? "Try again" : label}
      </Button>
    </>
  );
}

const refTooLong = (reference: string) =>
  reference.trim().length > 127 ? "Use up to 127 characters." : null;

export function DeliverSheet({
  order,
  onClose,
  onDone,
}: {
  order: SalesOrderDetail;
  onClose: () => void;
  onDone: (message: string) => void;
}): React.JSX.Element {
  const router = useRouter();
  const tenant = useActiveTenant();
  const rows = deliveryRows(order.lines);
  const [reference, setReference] = useState("");
  const [date, setDate] = useState(() => todayIsoDate());
  // The usual delivery is all of it.
  const [entries, setEntries] = useState<Record<string, string>>(() =>
    Object.fromEntries(rows.map((r) => [r.id, formatQty(r.ceiling)])),
  );
  const [warehouseId, setWarehouseId] = useState("");
  const [locationId, setLocationId] = useState("");
  const [resolution, setResolution] = useState<"reserved" | "release" | null>(
    null,
  );
  const [submitted, setSubmitted] = useState(false);

  const keys = suiteKeys(tenant);
  const warehouses = useQuery({
    queryKey: keys.warehouses(),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listWarehouses({ signal }),
  });
  const locations = useQuery({
    queryKey: keys.locations(),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listLocations({ signal }),
  });
  const defaults = useQuery({
    queryKey: keys.stockDefaults(order.book_id),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => getStockDefaults(order.book_id, { signal }),
  });

  const active = (warehouses.data ?? []).filter(
    (w) => w.lifecycle === "ACTIVE",
  );
  // The order's warehouse is where its stock is held.
  const warehouse =
    warehouseId ||
    active.find((w) => w.warehouse_id === order.warehouse_id)?.warehouse_id ||
    (active.length === 1 ? active[0]!.warehouse_id : "");
  const places = (locations.data ?? []).filter(
    (l) => l.warehouse_id === warehouse,
  );
  const usual = places.find((l) => l.is_default)?.location_id;

  const chosen = chosenQuantities(rows, entries);
  const lineOf = (id: string) =>
    order.lines.find((l) => l.sales_line_id === id)!;
  const stock = chosen.some(({ row }) => lineOf(row.id).inv_item_id !== null);
  const reserved = chosen.some(({ row }) => {
    const line = lineOf(row.id);
    return (
      line.reservation_state === "ACTIVE" && hasQuantity(line.reserved_qty)
    );
  });
  const away =
    reserved &&
    order.warehouse_id !== null &&
    (warehouse !== order.warehouse_id ||
      (locationId !== "" && locationId !== usual));

  const command = useGoods(
    "so-deliver",
    "delivery",
    (key) =>
      recordDelivery(
        {
          sales_order_id: order.sales_order_id,
          book_id: order.book_id,
          delivery_ref: reference.trim() || null,
          delivery_date: date,
          warehouse_id: warehouse,
          release_reservations: resolution === "release",
          lines: chosen.map(({ row, qty }) => ({
            sales_line_id: row.id,
            qty,
            location_id:
              lineOf(row.id).inv_item_id !== null ? locationId || null : null,
          })),
        },
        key,
      ),
    onClose,
    onDone,
  );
  // The server may also find the reservation elsewhere: then it is asked.
  const mismatch = away || /reserved at a different/.test(command.error ?? "");
  const reservedAt = order.warehouse_name ?? "the reserved warehouse";

  const over = "is left to deliver";
  const errors = {
    reference: refTooLong(reference),
    date: date ? null : "Enter a date.",
    quantities: rows.some((r) => quantityError(entries[r.id] ?? "", r, over))
      ? "Check the quantities."
      : chosen.length === 0
        ? "Enter a quantity for at least one line."
        : null,
    warehouse: warehouse ? null : "Choose the warehouse to deliver from.",
    resolution:
      mismatch && resolution === null
        ? "Choose what happens to the reservation."
        : null,
  };
  const noCosting = stock && defaults.data?.costing_policy === null;
  const noWarehouse = warehouses.data !== undefined && active.length === 0;
  const failed = warehouses.error ?? locations.error ?? defaults.error;
  const locked = command.pending || command.unknown;

  return (
    <Sheet
      open
      title="Deliver goods"
      onClose={onClose}
      footer={
        <Buttons
          label="Deliver goods"
          command={command}
          disabled={noCosting || noWarehouse || failed !== null}
          onClose={onClose}
          onPress={() => {
            setSubmitted(true);
            if (command.unknown || !Object.values(errors).some(Boolean))
              command.start();
          }}
        />
      }
    >
      {failed ? (
        <Notice
          tone="danger"
          action={
            <Button
              variant="ghost"
              size="sm"
              onPress={() => {
                void warehouses.refetch();
                void locations.refetch();
                void defaults.refetch();
              }}
            >
              Try again
            </Button>
          }
        >
          {`Couldn’t load stock settings. ${queryError(failed)}`}
        </Notice>
      ) : null}
      {noCosting || noWarehouse ? (
        <Notice
          tone="warning"
          action={
            <Button
              variant="ghost"
              size="sm"
              onPress={() => {
                onClose();
                router.push("/inventory/warehouses" as never);
              }}
            >
              Open warehouses
            </Button>
          }
        >
          {noWarehouse
            ? "No active warehouse."
            : "Choose a costing method first."}
        </Notice>
      ) : null}
      <Field
        label="Delivery note reference"
        disabled={locked}
        error={submitted ? errors.reference : null}
      >
        <TextField
          accessibilityLabel="Delivery note reference"
          autoCorrect={false}
          value={reference}
          onChangeText={setReference}
        />
      </Field>
      <Field
        label="Delivered on"
        disabled={locked}
        error={submitted ? errors.date : null}
      >
        <DateField value={date} onChange={setDate} disabled={locked} />
      </Field>
      <Quantities
        rows={rows}
        entries={entries}
        over={over}
        locked={locked}
        show={submitted}
        onChange={(id, text) => setEntries((e) => ({ ...e, [id]: text }))}
      />
      {submitted && errors.quantities ? (
        <Notice tone="danger">{errors.quantities}</Notice>
      ) : null}
      <Field
        label="Deliver from"
        disabled={locked}
        error={submitted ? errors.warehouse : null}
      >
        <SearchPicker
          label="Deliver from"
          placeholder="Choose a warehouse"
          value={warehouse}
          options={active.map((w) => ({
            value: w.warehouse_id,
            label: w.name,
          }))}
          onChange={(id) => {
            setWarehouseId(id);
            setLocationId("");
            setResolution(null);
            command.clear();
          }}
        />
      </Field>
      {stock && places.length > 0 ? (
        <Field label="Location" disabled={locked}>
          <SearchPicker
            label="Location"
            placeholder="Default"
            clearLabel="Default"
            value={locationId}
            options={places.map((l) => ({
              value: l.location_id,
              label: l.code,
            }))}
            onChange={(id) => {
              setLocationId(id);
              setResolution(null);
              command.clear();
            }}
          />
        </Field>
      ) : null}
      {mismatch || resolution !== null ? (
        <Field
          label={`Stock reserved at ${reservedAt}`}
          disabled={locked}
          error={submitted ? errors.resolution : null}
        >
          <Choice
            title={`Deliver from ${reservedAt}`}
            selected={resolution === "reserved"}
            onPress={() => {
              setResolution("reserved");
              setWarehouseId(order.warehouse_id ?? "");
              setLocationId("");
              command.clear();
            }}
          />
          <Choice
            title="Release reservation, deliver here"
            selected={resolution === "release"}
            onPress={() => {
              setResolution("release");
              command.clear();
            }}
          />
        </Field>
      ) : null}
      {command.error ? <Notice tone="danger">{command.error}</Notice> : null}
    </Sheet>
  );
}

export function ReturnSheet({
  delivery,
  onClose,
  onDone,
}: {
  delivery: Delivery;
  onClose: () => void;
  onDone: (message: string) => void;
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const detail = useQuery({
    queryKey: salesOrderKeys.delivery(tenant, delivery.delivery_id),
    staleTime: stale.feed,
    queryFn: ({ signal }) => getDelivery(delivery.delivery_id, { signal }),
  });
  const [reference, setReference] = useState("");
  const [date, setDate] = useState(() => todayIsoDate());
  const [entries, setEntries] = useState<Record<string, string>>({});
  const [submitted, setSubmitted] = useState(false);

  const rows = returnRows(detail.data?.lines ?? []);
  const chosen = chosenQuantities(rows, entries);
  const command = useGoods(
    "so-return",
    "return",
    (key) =>
      returnDelivery(
        {
          delivery_id: delivery.delivery_id,
          book_id: delivery.book_id,
          delivery_ref: reference.trim() || null,
          return_date: date,
          lines: chosen.map(({ row, qty }) => ({
            delivery_line_id: row.id,
            qty,
          })),
        },
        key,
      ),
    onClose,
    onDone,
  );
  const over = "can come back";
  const errors = {
    reference: refTooLong(reference),
    date: date ? null : "Enter a date.",
    quantities: rows.some((r) => quantityError(entries[r.id] ?? "", r, over))
      ? "Check the quantities."
      : chosen.length === 0
        ? "Enter a quantity for at least one line."
        : null,
  };
  const locked = command.pending || command.unknown;

  return (
    <Sheet
      open
      title="Return goods"
      subtitle={delivery.delivery_ref}
      onClose={onClose}
      footer={
        <Buttons
          label="Return goods"
          command={command}
          disabled={rows.length === 0}
          onClose={onClose}
          onPress={() => {
            setSubmitted(true);
            if (command.unknown) command.start();
            else if (!Object.values(errors).some(Boolean))
              confirmFirst(
                "Return these goods? A return cannot be undone.",
                "Return goods",
                command.start,
              );
          }}
        />
      }
    >
      {detail.isPending ? (
        <RowSkeleton />
      ) : detail.isError || !detail.data ? (
        <Notice
          tone="danger"
          action={
            <Button
              variant="ghost"
              size="sm"
              onPress={() => void detail.refetch()}
            >
              Try again
            </Button>
          }
        >
          {detail.isError
            ? queryError(detail.error)
            : "This delivery could not be found."}
        </Notice>
      ) : rows.length === 0 ? (
        <Notice tone="neutral">Everything already returned.</Notice>
      ) : (
        <>
          <Field
            label="Return note reference"
            disabled={locked}
            error={submitted ? errors.reference : null}
          >
            <TextField
              accessibilityLabel="Return note reference"
              autoCorrect={false}
              value={reference}
              onChangeText={setReference}
            />
          </Field>
          <Field
            label="Returned on"
            disabled={locked}
            error={submitted ? errors.date : null}
          >
            <DateField value={date} onChange={setDate} disabled={locked} />
          </Field>
          <Quantities
            rows={rows}
            entries={entries}
            over={over}
            locked={locked}
            show={submitted}
            onChange={(id, text) => setEntries((e) => ({ ...e, [id]: text }))}
          />
          {submitted && errors.quantities ? (
            <Notice tone="danger">{errors.quantities}</Notice>
          ) : null}
        </>
      )}
      {command.error ? <Notice tone="danger">{command.error}</Notice> : null}
    </Sheet>
  );
}
