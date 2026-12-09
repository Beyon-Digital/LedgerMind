//! A new sales order, or the edit of a draft (`?edit=`): the web's fields in
//! its order. Saving keeps a draft; it is confirmed from the order screen.

import React, { useRef, useState } from "react";
import { View } from "react-native";
import { useLocalSearchParams, useRouter } from "expo-router";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { formatAmount } from "@finops/api-client";
import {
  Button,
  EmptyState,
  ErrorState,
  Kv,
  NativeHost,
  NativeSwitch,
  NText,
  Notice,
  TextField,
  useTheme,
} from "@finops/ui-native";

import { DateField } from "../../components/date-field";
import { SearchPicker } from "../../components/search-picker";
import { ScreenShell } from "../../components/shell";
import { useBaseCurrency } from "../../lib/base-currency";
import { usePrimaryBook } from "../../lib/finance";
import {
  listActiveItems,
  listWarehouses,
  suiteKeys,
  type CatalogItem,
} from "../../lib/items";
import { usePartyOptions } from "../../lib/pickers";
import { decimalMoney } from "../../lib/purchase-orders";
import { stale } from "../../lib/query";
import {
  getSalesOrder,
  salesOrderKeys,
  type SalesOrderDetail,
} from "../../lib/sales";
import {
  blankSalesLine,
  createSalesOrder,
  hasSalesErrors,
  salesFormOf,
  salesLineAmount,
  salesOrderTotal,
  updateSalesOrder,
  validateSalesOrder,
  type SalesLineDraft,
  type SalesOrderForm,
} from "../../lib/sales-order-form";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import { todayIsoDate } from "../money/model";
import { LaneLoading } from "../money/shared";
import { Field } from "../purchases/shared";
import { useSalesCommand } from "./parts";

export function SalesOrderFormScreen(): React.JSX.Element {
  const { edit = "" } = useLocalSearchParams<{ edit?: string }>();
  const tenant = useActiveTenant();
  const draft = useQuery({
    queryKey: salesOrderKeys.order(tenant, edit),
    enabled: edit !== "",
    staleTime: stale.feed,
    queryFn: ({ signal }) => getSalesOrder(edit, { signal }),
  });

  if (!edit) return <OrderForm />;
  if (draft.data?.lifecycle === "DRAFT") {
    return <OrderForm draft={draft.data} />;
  }
  return (
    <ScreenShell title="Edit sales order">
      {draft.isPending ? (
        <LaneLoading />
      ) : draft.isError ? (
        <ErrorState
          title="Couldn’t load the order"
          body={queryError(draft.error)}
          onRetry={() => void draft.refetch()}
        />
      ) : (
        <EmptyState
          icon="search"
          title={draft.data ? "Only a draft can be changed" : "Order not found"}
        />
      )}
    </ScreenShell>
  );
}

function OrderForm({ draft }: { draft?: SalesOrderDetail }): React.JSX.Element {
  const router = useRouter();
  const { colors } = useTheme();
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const book = usePrimaryBook();
  const bookId = draft?.book_id ?? book.data ?? null;
  const base = useBaseCurrency();
  const currency = draft?.currency ?? base;
  const customers = usePartyOptions("CUSTOMER");
  const items = useQuery({
    queryKey: suiteKeys(tenant).activeItems(),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listActiveItems({ signal }),
  });
  const warehouses = useQuery({
    queryKey: suiteKeys(tenant).warehouses(),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listWarehouses({ signal }),
  });

  const [form, setForm] = useState<SalesOrderForm>(() =>
    draft
      ? salesFormOf(draft)
      : {
          partyId: "",
          orderDate: todayIsoDate(),
          requestedDate: "",
          reference: "",
          warehouseId: "",
          reserveStock: false,
          memo: "",
          lines: [blankSalesLine(0)],
        },
  );
  const [submitted, setSubmitted] = useState(false);
  const rowIds = useRef(form.lines.length);
  const patch = (next: Partial<SalesOrderForm>) =>
    setForm((f) => ({ ...f, ...next }));
  const change = (rowId: number, next: Partial<SalesLineDraft>) =>
    setForm((f) => ({
      ...f,
      lines: f.lines.map((l) => (l.rowId === rowId ? { ...l, ...next } : l)),
    }));

  const save = useSalesCommand({
    prefix: draft ? "so-update" : "so-create",
    run: (key) =>
      draft
        ? updateSalesOrder(form, draft, key)
        : createSalesOrder(form, bookId as string, key),
    fallback: draft
      ? "The order could not be saved. Nothing was changed."
      : "The order could not be created. Nothing was recorded.",
    success: draft ? "Draft saved" : "Sales order created",
    onDone: async (orderId) => {
      await client.invalidateQueries({
        queryKey: salesOrderKeys.root(tenant),
      });
      if (draft && router.canGoBack()) router.back();
      else router.replace(`/sales/orders/${orderId}` as never);
    },
  });

  const found = validateSalesOrder(form);
  const errors = submitted ? found : { lines: [] as typeof found.lines };
  const locked = save.pending || save.unknown;
  const total = salesOrderTotal(form.lines);
  const money = (amount: string) => formatAmount(amount, currency);

  const customerOptions =
    form.partyId && !customers.some((c) => c.value === form.partyId)
      ? [
          { value: form.partyId, label: draft?.customer_name ?? "Customer" },
          ...customers,
        ]
      : customers;
  const itemOptions = (line: SalesLineDraft) => {
    const options = (items.data ?? []).map((item) => ({
      value: item.catalog_item_id,
      label: item.label,
      subtitle: item.sku,
    }));
    return line.itemId && !options.some((o) => o.value === line.itemId)
      ? [{ value: line.itemId, label: line.itemName, subtitle: "" }, ...options]
      : options;
  };
  /** Fills only what the person has not typed. */
  const chooseItem = (line: SalesLineDraft, itemId: string) => {
    const item: CatalogItem | undefined = items.data?.find(
      (i) => i.catalog_item_id === itemId,
    );
    if (!item) {
      change(line.rowId, { itemId: "", itemName: "", stock: false });
      return;
    }
    const price = item.prices.find((p) => p.currency === currency)?.unit_price;
    change(line.rowId, {
      itemId,
      itemName: item.label,
      stock: item.inv_item_id !== null,
      description: line.description.trim() ? line.description : item.label,
      uom: line.uom.trim() ? line.uom : (item.uom_code ?? ""),
      unitPrice: line.unitPrice.trim() ? line.unitPrice : (price ?? ""),
    });
  };

  const text = (
    label: string,
    value: string,
    onChangeText: (value: string) => void,
    error?: string,
    decimal = false,
    name = label,
  ) => (
    <Field label={label} error={error} disabled={locked}>
      <TextField
        accessibilityLabel={name}
        editable={!locked}
        autoCorrect={false}
        inputMode={decimal ? "decimal" : "text"}
        invalid={!!error}
        value={value}
        onChangeText={onChangeText}
      />
    </Field>
  );

  return (
    <ScreenShell
      title={draft ? "Edit sales order" : "New sales order"}
      scrollProps={{ keyboardShouldPersistTaps: "handled" }}
    >
      <Field label="Customer" error={errors.customer} disabled={locked}>
        <SearchPicker
          label="Customer"
          placeholder="Choose a customer"
          value={form.partyId}
          options={customerOptions}
          onChange={(partyId) => patch({ partyId })}
        />
      </Field>
      <Field label="Order date" error={errors.orderDate} disabled={locked}>
        <DateField
          value={form.orderDate}
          onChange={(orderDate) => patch({ orderDate })}
          disabled={locked}
        />
      </Field>
      <Field label="Delivery wanted by" disabled={locked}>
        <DateField
          value={form.requestedDate}
          onChange={(requestedDate) => patch({ requestedDate })}
          disabled={locked}
          required={false}
        />
      </Field>
      {text(
        "Customer's reference",
        form.reference,
        (reference) => patch({ reference }),
        errors.reference,
      )}
      <Field label="Warehouse" error={errors.warehouse} disabled={locked}>
        <SearchPicker
          label="Warehouse"
          placeholder="No warehouse"
          clearLabel="No warehouse"
          value={form.warehouseId}
          options={(warehouses.data ?? [])
            .filter((w) => w.lifecycle === "ACTIVE")
            .map((w) => ({ value: w.warehouse_id, label: w.name }))}
          onChange={(warehouseId) => patch({ warehouseId })}
        />
      </Field>
      <NativeHost fit>
        <NativeSwitch
          label="Reserve stock when the order is confirmed"
          value={form.reserveStock}
          disabled={locked}
          onValueChange={(reserveStock) => patch({ reserveStock })}
        />
      </NativeHost>
      {text("Note", form.memo, (memo) => patch({ memo }), errors.memo)}

      {form.lines.map((line, index) => {
        const n = index + 1;
        const lineErrors = errors.lines[index];
        const amount = salesLineAmount(line);
        return (
          <View key={line.rowId} accessibilityLabel={`Line ${n}`}>
            <NText variant="heading" color={colors.textPrimary}>
              {`Line ${n}`}
            </NText>
            <Field label="Item" disabled={locked}>
              <SearchPicker
                label={`Item, line ${n}`}
                placeholder={items.isLoading ? "Loading…" : "No item"}
                clearLabel="No item"
                value={line.itemId}
                options={itemOptions(line)}
                onChange={(itemId) => chooseItem(line, itemId)}
              />
            </Field>
            {text(
              "Description",
              line.description,
              (description) => change(line.rowId, { description }),
              lineErrors?.description,
              false,
              `Description, line ${n}`,
            )}
            {text(
              "Quantity",
              line.quantity,
              (quantity) => change(line.rowId, { quantity }),
              lineErrors?.quantity,
              true,
              `Quantity, line ${n}`,
            )}
            {text(
              "Unit",
              line.uom,
              (uom) => change(line.rowId, { uom }),
              lineErrors?.uom,
              false,
              `Unit, line ${n}`,
            )}
            {text(
              currency ? `Unit price (${currency})` : "Unit price",
              line.unitPrice,
              (unitPrice) => change(line.rowId, { unitPrice }),
              lineErrors?.unitPrice,
              true,
              `Unit price, line ${n}`,
            )}
            {text(
              "Discount (%)",
              line.discount,
              (discount) => change(line.rowId, { discount }),
              lineErrors?.discount,
              true,
              `Discount, line ${n}`,
            )}
            {line.stock ? (
              <NText variant="small" color={colors.textTertiary}>
                Tracked in stock
              </NText>
            ) : null}
            {amount ? (
              <Kv label="Line total" value={money(decimalMoney(amount))} />
            ) : null}
            {form.lines.length > 1 && !locked ? (
              <Button
                variant="ghost"
                size="sm"
                icon="close"
                onPress={() =>
                  patch({
                    lines: form.lines.filter((l) => l.rowId !== line.rowId),
                  })
                }
              >
                {`Remove line ${n}`}
              </Button>
            ) : null}
          </View>
        );
      })}
      <Button
        variant="secondary"
        icon="plus"
        disabled={locked}
        onPress={() =>
          patch({
            lines: [...form.lines, blankSalesLine(rowIds.current++)],
          })
        }
      >
        Add line
      </Button>
      <Kv label="Order total" value={total ? money(total) : "–"} />

      {items.isError || warehouses.isError ? (
        <Notice
          tone="danger"
          action={
            <Button
              variant="ghost"
              size="sm"
              onPress={() => {
                void items.refetch();
                void warehouses.refetch();
              }}
            >
              Try again
            </Button>
          }
        >
          {`Couldn’t load items or warehouses. ${queryError(items.error ?? warehouses.error)}`}
        </Notice>
      ) : null}
      {!bookId && !book.isLoading ? (
        <Notice tone="danger">No accounting book yet.</Notice>
      ) : null}
      {save.error ? <Notice tone="danger">{save.error}</Notice> : null}
      <Button
        block
        size="lg"
        loading={save.pending}
        disabled={save.pending || !bookId}
        onPress={() => {
          setSubmitted(true);
          save.clear();
          if (save.unknown || !hasSalesErrors(found)) save.start();
        }}
      >
        {save.unknown ? "Try again" : draft ? "Save changes" : "Create order"}
      </Button>
    </ScreenShell>
  );
}
