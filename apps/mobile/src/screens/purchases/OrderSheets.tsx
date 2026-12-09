//! What goods do to an order, as sheets over it: receive, return, put into stock
//! and reject. Receiving and returning move stock and post the books in one
//! command; a return cannot be undone, so it asks first.

import React, { useState } from "react";
import { useRouter } from "expo-router";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { formatMoney } from "@finops/api-client";
import { Button, Kv, Notice, TextField } from "@finops/ui-native";

import { DateField } from "../../components/date-field";
import { SearchPicker } from "../../components/search-picker";
import { Sheet } from "../../components/sheet";
import { usePrimaryBook } from "../../lib/finance";
import { useChart } from "../../lib/pickers";
import {
  add,
  decidePurchaseOrder,
  decimalMoney,
  documentPlan,
  entryError,
  formatQty,
  getReceiptLines,
  getStockDefaults,
  listLocations,
  listWarehouses,
  orderName,
  orderRefusal,
  putIntoStock,
  putPlan,
  receivableLines,
  receiveGoods,
  returnable,
  returnableLines,
  type Dec,
  type PoLineRow,
  type PurchaseOrderRow,
  type ReceiptRow,
} from "../../lib/purchase-orders";
import { useAttemptKey } from "../../lib/purchases";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import { todayIsoDate } from "../money/model";
import { confirm, Field, Loading } from "./shared";

const money = (value: Dec, currency: string) =>
  formatMoney(decimalMoney(value), currency);

/** The book, its stock settings, the warehouses and the chart. */
function useSetup(warehouseId: string) {
  const tenant = useActiveTenant();
  const book = usePrimaryBook();
  const bookId = book.data ?? null;
  const chart = useChart();
  const root = [...workspaceKeys.tenant(tenant), "stock"];
  const defaults = useQuery({
    queryKey: [...root, "defaults", bookId],
    staleTime: stale.accounts,
    enabled: bookId != null,
    queryFn: ({ signal }) => getStockDefaults(bookId as string, { signal }),
  });
  const warehouses = useQuery({
    queryKey: [...root, "warehouses"],
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listWarehouses({ signal }),
  });
  const warehouse =
    warehouseId ||
    (warehouses.data?.length === 1 ? warehouses.data[0]!.warehouse_id : "");
  const locations = useQuery({
    queryKey: [...root, "locations", warehouse],
    staleTime: stale.accounts,
    enabled: warehouse !== "",
    queryFn: ({ signal }) => listLocations(warehouse, { signal }),
  });
  const accounts = (chart.data ?? [])
    .filter((a) => a.is_active)
    .map((a) => ({
      value: a.account_number,
      label: a.account_name,
      subtitle: a.account_number,
    }));
  return {
    bookId,
    defaults,
    warehouses,
    warehouse,
    locations: locations.data ?? [],
    accounts,
  };
}

type Setup = ReturnType<typeof useSetup>;

function SetupNotices({
  setup,
  needsStock,
  onLeave,
}: {
  setup: Setup;
  needsStock: boolean;
  onLeave: () => void;
}): React.JSX.Element | null {
  const router = useRouter();
  const failed = setup.defaults.error ?? setup.warehouses.error;
  const noCosting =
    needsStock &&
    setup.defaults.data != null &&
    setup.defaults.data.costing_policy === null;
  const noWarehouse = needsStock && setup.warehouses.data?.length === 0;
  if (failed) {
    return (
      <Notice
        tone="danger"
        action={
          <Button
            variant="ghost"
            size="sm"
            onPress={() => {
              void setup.defaults.refetch();
              void setup.warehouses.refetch();
            }}
          >
            Try again
          </Button>
        }
      >
        {`Couldn’t load stock settings. ${queryError(failed)}`}
      </Notice>
    );
  }
  if (!noCosting && !noWarehouse) return null;
  return (
    <Notice
      tone="warning"
      action={
        <Button
          variant="ghost"
          size="sm"
          onPress={() => {
            onLeave();
            router.push("/inventory/warehouses" as never);
          }}
        >
          Open warehouses
        </Button>
      }
    >
      {noWarehouse ? "No active warehouse." : "Choose a costing method first."}
    </Notice>
  );
}

function Place({
  setup,
  locationId,
  onWarehouse,
  onLocation,
  error,
}: {
  setup: Setup;
  locationId: string;
  onWarehouse: (id: string) => void;
  onLocation: (id: string) => void;
  error?: string | null;
}): React.JSX.Element {
  return (
    <>
      <Field label="Warehouse" error={error}>
        <SearchPicker
          label="Warehouse"
          placeholder="Choose a warehouse"
          value={setup.warehouse}
          options={(setup.warehouses.data ?? []).map((w) => ({
            value: w.warehouse_id,
            label: w.name,
            subtitle: w.code,
          }))}
          onChange={(id) => {
            onWarehouse(id);
            onLocation("");
          }}
        />
      </Field>
      {setup.locations.length > 0 ? (
        <Field label="Location">
          <SearchPicker
            label="Location"
            placeholder="Default"
            clearLabel="Default"
            value={locationId}
            options={setup.locations.map((l) => ({
              value: l.location_id,
              label: l.code,
            }))}
            onChange={onLocation}
          />
        </Field>
      ) : null}
    </>
  );
}

function AccountPicker({
  label,
  setup,
  value,
  onChange,
  error,
}: {
  label: string;
  setup: Setup;
  value: string;
  onChange: (number: string) => void;
  error?: string | null;
}): React.JSX.Element {
  return (
    <Field label={label} error={error}>
      <SearchPicker
        label={label}
        placeholder="Choose an account"
        value={value}
        options={setup.accounts}
        onChange={onChange}
      />
    </Field>
  );
}

function SheetButtons({
  label,
  pending,
  disabled,
  onClose,
  onPress,
}: {
  label: string;
  pending: boolean;
  disabled?: boolean;
  onClose: () => void;
  onPress: () => void;
}): React.JSX.Element {
  return (
    <>
      <Button variant="ghost" onPress={onClose}>
        Cancel
      </Button>
      <Button
        disabled={disabled || pending}
        loading={pending}
        onPress={onPress}
      >
        {label}
      </Button>
    </>
  );
}

/** Receive goods against the order, or send them back. */
export function MoveGoodsSheet({
  kind,
  order,
  lines,
  onClose,
  onDone,
}: {
  kind: "RECEIPT" | "RETURN";
  order: PurchaseOrderRow;
  lines: PoLineRow[];
  onClose: () => void;
  onDone: (message: string) => void;
}): React.JSX.Element {
  const returning = kind === "RETURN";
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const movable = returning ? returnableLines(lines) : receivableLines(lines);
  const [reference, setReference] = useState("");
  const [date, setDate] = useState(() => todayIsoDate());
  const [entries, setEntries] = useState<Record<string, string>>(() =>
    // The usual delivery is all of it; a return is picked line by line.
    returning
      ? {}
      : Object.fromEntries(
          movable.map((line) => [line.po_line_id, line.outstanding]),
        ),
  );
  const [warehouseId, setWarehouseId] = useState("");
  const [locationId, setLocationId] = useState("");
  const [grniChoice, setGrni] = useState("");
  const [adjustmentChoice, setAdjustment] = useState("");
  const [submitted, setSubmitted] = useState(false);
  const attempt = useAttemptKey(returning ? "po-return" : "po-receive");
  const setup = useSetup(warehouseId);

  const grni =
    grniChoice || setup.defaults.data?.accounts.grni?.account_number || "";
  const adjustment =
    adjustmentChoice ||
    setup.defaults.data?.accounts.stock_adjustment?.account_number ||
    "";
  const plan = documentPlan(movable, entries);
  const total = add(plan.stockValue, plan.otherValue);
  const needsStock = plan.stockLines > 0;
  const lineError = (line: PoLineRow) =>
    entryError(
      entries[line.po_line_id] ?? "",
      returning ? returnable(line) : undefined,
    );
  const errors = {
    reference: reference.trim() ? null : "Enter the reference.",
    quantities: movable.some((line) => lineError(line))
      ? "Check the quantities."
      : plan.lines.length === 0
        ? "Enter a quantity for at least one line."
        : null,
    date: date ? null : "Enter a date.",
    warehouse:
      !returning && needsStock && !setup.warehouse
        ? "Choose a warehouse."
        : null,
    account: grni ? null : "Choose an account.",
    adjustment:
      returning && needsStock && !adjustment ? "Choose an account." : null,
    lines:
      !returning && plan.withoutAccount
        ? `${plan.withoutAccount.description} has no account to book it to, so it cannot be received here.`
        : null,
  };
  const invalid = Object.values(errors).some(Boolean);
  const blocked =
    !setup.bookId ||
    (!returning &&
      needsStock &&
      (setup.warehouses.data?.length === 0 ||
        setup.defaults.data?.costing_policy === null));

  const save = useMutation({
    mutationFn: async () => {
      const input = {
        po_id: order.po_id,
        doc_kind: kind,
        receipt_ref: reference.trim(),
        doc_date: date,
        lines: plan.lines,
        warehouse_id: !returning && needsStock ? setup.warehouse : null,
        location_id: !returning && needsStock ? locationId || null : null,
        book_id: setup.bookId as string,
        grni_account_number: grni,
        stock_adjustment_account_number:
          returning && needsStock ? adjustment : null,
      };
      const result = await receiveGoods(input, attempt.for(input));
      attempt.settled();
      if (result.conflict) throw new Error("conflict");
      return result;
    },
    onSuccess: async (result) => {
      await client.invalidateQueries({
        queryKey: workspaceKeys.tenant(tenant),
      });
      const ref = reference.trim();
      onDone(
        result.deduplicated
          ? `${ref} was already recorded.`
          : result.lifecycle === "PENDING_TOLERANCE"
            ? `Recorded ${ref}: waiting for approval.`
            : `${returning ? "Returned" : "Received"} ${ref}.`,
      );
      onClose();
    },
    onError: (error) => attempt.settled(error),
  });

  const submit = () => {
    setSubmitted(true);
    if (invalid || blocked) return;
    if (!returning) {
      save.mutate();
      return;
    }
    confirm(
      `Return goods on ${orderName(order)}?`,
      "Return goods",
      () => save.mutate(),
      `This cannot be undone: ${money(total, order.currency)} comes off goods received not invoiced.`,
    );
  };

  const label = returning ? "Return goods" : "Receive goods";
  return (
    <Sheet
      open
      title={label}
      onClose={onClose}
      footer={
        <SheetButtons
          label={label}
          pending={save.isPending}
          disabled={blocked}
          onClose={onClose}
          onPress={submit}
        />
      }
    >
      <SetupNotices
        setup={setup}
        needsStock={!returning && needsStock}
        onLeave={onClose}
      />
      <Field
        label={returning ? "Return note reference" : "Delivery note reference"}
        error={submitted ? errors.reference : null}
      >
        <TextField
          accessibilityLabel="Reference"
          maxLength={127}
          autoCorrect={false}
          value={reference}
          onChangeText={setReference}
        />
      </Field>
      <Field
        label={returning ? "Returned on" : "Received on"}
        error={submitted ? errors.date : null}
      >
        <DateField value={date} onChange={setDate} />
      </Field>
      {movable.map((line) => (
        <Field
          key={line.po_line_id}
          label={`${line.description}${line.uom_code ? ` (${line.uom_code})` : ""}`}
          error={submitted ? lineError(line) : null}
        >
          <TextField
            accessibilityLabel={`Quantity of ${line.description}`}
            inputMode="decimal"
            placeholder={
              returning ? `Up to ${formatQty(returnable(line))}` : undefined
            }
            value={entries[line.po_line_id] ?? ""}
            onChangeText={(text) =>
              setEntries((prev) => ({ ...prev, [line.po_line_id]: text }))
            }
          />
        </Field>
      ))}
      {!returning && needsStock ? (
        <Place
          setup={setup}
          locationId={locationId}
          onWarehouse={setWarehouseId}
          onLocation={setLocationId}
          error={submitted ? errors.warehouse : null}
        />
      ) : null}
      <AccountPicker
        label="Goods received not invoiced account"
        setup={setup}
        value={grni}
        onChange={setGrni}
        error={submitted ? errors.account : null}
      />
      {returning && needsStock ? (
        <AccountPicker
          label="Stock adjustment account"
          setup={setup}
          value={adjustment}
          onChange={setAdjustment}
          error={submitted ? errors.adjustment : null}
        />
      ) : null}
      {plan.lines.length > 0 ? (
        <Kv
          label={returning ? "Total returned" : "Total received"}
          value={money(total, order.currency)}
        />
      ) : null}
      {plan.overOrder && !returning ? (
        <Notice tone="warning">Over order quantity: needs approval.</Notice>
      ) : null}
      {submitted && (errors.quantities || errors.lines) ? (
        <Notice tone="danger">{errors.quantities ?? errors.lines}</Notice>
      ) : null}
      {save.error ? (
        <Notice tone="danger">
          {save.error.message === "conflict"
            ? "A document with this reference is already recorded with different quantities. Use another reference."
            : orderRefusal(
                save.error,
                "It could not be recorded. Nothing was recorded.",
              )}
        </Notice>
      ) : null}
    </Sheet>
  );
}

/** An approved receipt that has not moved yet: into stock, once. */
export function PutIntoStockSheet({
  receipt,
  lines,
  onClose,
  onDone,
}: {
  receipt: ReceiptRow;
  lines: PoLineRow[];
  onClose: () => void;
  onDone: (message: string) => void;
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const [date, setDate] = useState(() => todayIsoDate());
  const [warehouseId, setWarehouseId] = useState("");
  const [locationId, setLocationId] = useState("");
  const [accountChoice, setAccount] = useState("");
  const [submitted, setSubmitted] = useState(false);
  const attempt = useAttemptKey("po-put-into-stock");
  const setup = useSetup(warehouseId);
  const receiptLines = useQuery({
    queryKey: [...workspaceKeys.tenant(tenant), "receipt", receipt.receipt_id],
    queryFn: ({ signal }) => getReceiptLines(receipt.receipt_id, { signal }),
  });
  const account =
    accountChoice || setup.defaults.data?.accounts.grni?.account_number || "";
  const plan = receiptLines.data ? putPlan(receiptLines.data, lines) : null;
  const needsStock = (plan?.lines.length ?? 0) > 0;
  const errors = {
    warehouse: needsStock && !setup.warehouse ? "Choose a warehouse." : null,
    account: account ? null : "Choose an account.",
    date: date ? null : "Enter a date.",
    lines: plan?.withoutAccount
      ? `${plan.withoutAccount.description} has no account to book it to.`
      : plan?.missing
        ? "This receipt names a line that is no longer on the order. Refresh."
        : null,
  };
  const invalid = Object.values(errors).some(Boolean);
  const blocked =
    !plan ||
    !setup.bookId ||
    (needsStock &&
      (setup.warehouses.data?.length === 0 ||
        setup.defaults.data?.costing_policy === null));

  const save = useMutation({
    mutationFn: () => {
      const input = {
        receipt_id: receipt.receipt_id,
        warehouse_id: needsStock ? setup.warehouse : null,
        book_id: setup.bookId as string,
        accounting_date: date,
        offset_account_number: account,
        lines: plan!.lines.map((line) => ({
          ...line,
          location_id: locationId || null,
        })),
        accrue_only: plan!.accrueOnly,
      };
      return putIntoStock(input, attempt.for(input));
    },
    onSuccess: async () => {
      attempt.settled();
      await client.invalidateQueries({
        queryKey: workspaceKeys.tenant(tenant),
      });
      onDone(`${receipt.receipt_ref} recorded.`);
      onClose();
    },
    onError: (error) => attempt.settled(error),
  });

  const label =
    receipt.goods_line_count > 0 ? "Put into stock" : "Record in the books";
  return (
    <Sheet
      open
      title={label}
      onClose={onClose}
      footer={
        <SheetButtons
          label={label}
          pending={save.isPending}
          disabled={blocked}
          onClose={onClose}
          onPress={() => {
            setSubmitted(true);
            if (!invalid) save.mutate();
          }}
        />
      }
    >
      <Kv label="Receipt" value={receipt.receipt_ref} />
      <SetupNotices setup={setup} needsStock={needsStock} onLeave={onClose} />
      {receiptLines.isLoading ? <Loading /> : null}
      {receiptLines.error ? (
        <Notice
          tone="danger"
          action={
            <Button
              variant="ghost"
              size="sm"
              onPress={() => void receiptLines.refetch()}
            >
              Try again
            </Button>
          }
        >
          The receipt could not be read.
        </Notice>
      ) : null}
      {needsStock ? (
        <Place
          setup={setup}
          locationId={locationId}
          onWarehouse={setWarehouseId}
          onLocation={setLocationId}
          error={submitted ? errors.warehouse : null}
        />
      ) : null}
      <Field label="Dated" error={submitted ? errors.date : null}>
        <DateField value={date} onChange={setDate} />
      </Field>
      <AccountPicker
        label="Goods received not invoiced account"
        setup={setup}
        value={account}
        onChange={setAccount}
        error={submitted ? errors.account : null}
      />
      {plan ? (
        <Kv
          label="Total"
          value={money(add(plan.stockValue, plan.otherValue), receipt.currency)}
        />
      ) : null}
      {submitted && errors.lines ? (
        <Notice tone="danger">{errors.lines}</Notice>
      ) : null}
      {save.error ? (
        <Notice tone="danger">
          {orderRefusal(
            save.error,
            "The receipt could not be put into stock. Nothing was recorded.",
          )}
        </Notice>
      ) : null}
    </Sheet>
  );
}

export function RejectOrderSheet({
  order,
  onClose,
}: {
  order: PurchaseOrderRow;
  onClose: () => void;
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const [reason, setReason] = useState("");
  const attempt = useAttemptKey("po-reject");
  const reject = useMutation({
    meta: { success: "Order rejected" },
    mutationFn: () => {
      const text = reason.trim() || null;
      return decidePurchaseOrder(
        order.po_id,
        "REJECT",
        text,
        attempt.for([order.po_id, text]),
      );
    },
    onSuccess: async () => {
      attempt.settled();
      await client.invalidateQueries({
        queryKey: workspaceKeys.tenant(tenant),
      });
      onClose();
    },
    onError: (error) => attempt.settled(error),
  });
  return (
    <Sheet
      open
      title={`Reject ${orderName(order)}?`}
      onClose={onClose}
      footer={
        <SheetButtons
          label="Reject order"
          pending={reject.isPending}
          onClose={onClose}
          onPress={() => reject.mutate()}
        />
      }
    >
      <Field label="Reason">
        <TextField
          accessibilityLabel="Reason"
          maxLength={200}
          value={reason}
          onChangeText={setReason}
        />
      </Field>
      {reject.error ? (
        <Notice tone="danger">
          {orderRefusal(reject.error, "The order could not be rejected.")}
        </Notice>
      ) : null}
    </Sheet>
  );
}
