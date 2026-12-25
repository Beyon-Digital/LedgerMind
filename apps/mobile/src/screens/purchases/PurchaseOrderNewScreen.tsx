//! A new purchase order with the web's fields: a vendor, a currency, a
//! reference and lines. A line whose item is kept in stock needs no account;
//! every other line says where its cost belongs. It is saved as a draft and
//! submitted from the order screen.

import React, { useRef, useState } from "react";
import { View } from "react-native";
import { useRouter } from "expo-router";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { formatAmount } from "@finops/api-client";
import {
  Button,
  ErrorState,
  Kv,
  NText,
  Notice,
  StatusTabs,
  TextField,
  useTheme,
} from "@finops/ui-native";

import { SearchPicker } from "../../components/search-picker";
import { ScreenShell } from "../../components/shell";
import { usePrimaryBook } from "../../lib/finance";
import { listActiveItems, suiteKeys } from "../../lib/items";
import { accountOptions, useChart, usePartyOptions } from "../../lib/pickers";
import { getPreferences } from "../../lib/preferences";
import {
  blankOrderLine,
  createPurchaseOrder,
  hasOrderErrors,
  orderKeys,
  orderLineAmount,
  orderRefusal,
  orderTotal,
  validateOrder,
  type OrderForm,
  type OrderLineDraft,
} from "../../lib/purchase-orders";
import { CURRENCIES, isRefusal } from "../../lib/purchases";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import { Field, Loading } from "./shared";
import { useEntryKey } from "../../lib/attempt-key";

const KINDS = [
  { value: "GOODS", label: "Goods" },
  { value: "SERVICE", label: "Service" },
] as const;

export function PurchaseOrderNewScreen(): React.JSX.Element {
  const router = useRouter();
  const { colors } = useTheme();
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const book = usePrimaryBook();
  const bookId = book.data ?? null;
  const chart = useChart();
  const vendors = usePartyOptions("VENDOR");
  const preferences = useQuery({
    queryKey: workspaceKeys.preferences(tenant),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => getPreferences({ signal }),
  });
  const items = useQuery({
    queryKey: suiteKeys(tenant).activeItems(),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listActiveItems({ signal }),
  });

  const rowIds = useRef(1);
  const [values, setValues] = useState<OrderForm>(() => ({
    vendorId: "",
    currency: null,
    reference: "",
    lines: [blankOrderLine(0)],
  }));
  const [submitted, setSubmitted] = useState(false);
  const attempt = useEntryKey("po-create");

  const currency = values.currency ?? preferences.data?.base_currency ?? null;
  const form: OrderForm = { ...values, currency };
  const patch = (next: Partial<OrderForm>) =>
    setValues((v) => ({ ...v, ...next }));
  const change = (rowId: number, next: Partial<OrderLineDraft>) =>
    setValues((v) => ({
      ...v,
      lines: v.lines.map((l) => (l.rowId === rowId ? { ...l, ...next } : l)),
    }));

  const save = useMutation({
    meta: { success: "Purchase order created" },
    mutationFn: () =>
      createPurchaseOrder(form, bookId as string, attempt.key()),
    onSuccess: async (poId) => {
      attempt.settle();
      await client.invalidateQueries({ queryKey: orderKeys.root(tenant) });
      router.replace(`/purchases/orders/${poId}` as never);
    },
    onError: (error) => attempt.settle(error),
  });

  const title = "New purchase order";
  if (book.isLoading) {
    return (
      <ScreenShell title={title}>
        <Loading />
      </ScreenShell>
    );
  }
  if (book.error) {
    return (
      <ScreenShell title={title}>
        <ErrorState
          title="Couldn’t check this workspace’s books"
          body={queryError(book.error)}
          onRetry={() => void book.refetch()}
        />
      </ScreenShell>
    );
  }

  const found = validateOrder(form);
  const errors = submitted ? found : { lines: [] as typeof found.lines };
  // A lost answer: the form waits for the same submit.
  const unknown = save.isError && !isRefusal(save.error);
  const locked = save.isPending || unknown;
  const total = orderTotal(form.lines);
  const money = (amount: string) => formatAmount(amount, currency);
  const accounts = accountOptions(
    (chart.data ?? []).filter(
      (a) => a.account_type.toUpperCase() === "EXPENSE",
    ),
    ["EXPENSE"],
  );

  /** Fills only what the person has not typed. */
  const chooseItem = (line: OrderLineDraft, itemId: string) => {
    const item = items.data?.find((i) => i.catalog_item_id === itemId);
    if (!item) {
      change(line.rowId, { itemId: "", tracked: false });
      return;
    }
    const tracked = item.inv_item_id !== null;
    change(line.rowId, {
      itemId,
      tracked,
      kind: item.item_kind === "SERVICE" ? "SERVICE" : "GOODS",
      description: line.description.trim() ? line.description : item.label,
      uom: line.uom.trim() ? line.uom : (item.uom_code ?? ""),
      accountId: tracked ? "" : line.accountId,
    });
  };

  const text = (
    label: string,
    name: string,
    value: string,
    onChangeText: (value: string) => void,
    error?: string,
    decimal = false,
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
      title={title}
      scrollProps={{ keyboardShouldPersistTaps: "handled" }}
    >
      <Field label="Vendor" error={errors.vendor} disabled={locked}>
        <SearchPicker
          label="Vendor"
          placeholder="Choose a vendor"
          value={form.vendorId}
          options={vendors}
          onChange={(vendorId) => patch({ vendorId })}
        />
      </Field>
      <Field label="Currency" error={errors.currency} disabled={locked}>
        <SearchPicker
          label="Currency"
          placeholder="Choose a currency"
          value={currency ?? ""}
          options={[
            ...new Set([...CURRENCIES, ...(currency ? [currency] : [])]),
          ].map((code) => ({ value: code, label: code }))}
          onChange={(next) => patch({ currency: next })}
        />
      </Field>
      {text(
        "Your reference",
        "Your reference",
        form.reference,
        (reference) => patch({ reference }),
        errors.reference,
      )}

      {form.lines.map((line, index) => {
        const n = index + 1;
        const lineErrors = errors.lines[index];
        const amount = orderLineAmount(line);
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
                options={(items.data ?? []).map((item) => ({
                  value: item.catalog_item_id,
                  label: item.label,
                  subtitle: item.sku,
                }))}
                onChange={(itemId) => chooseItem(line, itemId)}
              />
            </Field>
            {text(
              "Description",
              `Description, line ${n}`,
              line.description,
              (description) => change(line.rowId, { description }),
              lineErrors?.description,
            )}
            {text(
              "Quantity",
              `Quantity, line ${n}`,
              line.quantity,
              (quantity) => change(line.rowId, { quantity }),
              lineErrors?.quantity,
              true,
            )}
            {text(
              "Unit",
              `Unit, line ${n}`,
              line.uom,
              (uom) => change(line.rowId, { uom }),
              lineErrors?.uom,
            )}
            {text(
              currency ? `Unit price (${currency})` : "Unit price",
              `Unit price, line ${n}`,
              line.unitPrice,
              (unitPrice) => change(line.rowId, { unitPrice }),
              lineErrors?.unitPrice,
              true,
            )}
            {text(
              "Over-receipt tolerance (%)",
              `Over-receipt tolerance, line ${n}`,
              line.tolerance,
              (tolerance) => change(line.rowId, { tolerance }),
              lineErrors?.tolerance,
              true,
            )}
            {line.tracked ? (
              <NText variant="small" color={colors.textTertiary}>
                Tracked in stock
              </NText>
            ) : (
              <>
                <Field label="Type" disabled={locked}>
                  <StatusTabs
                    options={KINDS}
                    value={line.kind}
                    onChange={(kind) => change(line.rowId, { kind })}
                  />
                </Field>
                <Field
                  label="Account"
                  error={lineErrors?.account}
                  disabled={locked}
                >
                  <SearchPicker
                    label={`Account, line ${n}`}
                    placeholder={
                      chart.isLoading ? "Loading…" : "Choose an account"
                    }
                    value={line.accountId}
                    options={accounts}
                    onChange={(accountId) => change(line.rowId, { accountId })}
                  />
                </Field>
              </>
            )}
            {amount ? <Kv label="Line total" value={money(amount)} /> : null}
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
            lines: [...form.lines, blankOrderLine(rowIds.current++)],
          })
        }
      >
        Add line
      </Button>
      <Kv label="Order total" value={total ? money(total) : "–"} />

      {items.isError || chart.isError ? (
        <Notice
          tone="danger"
          action={
            <Button
              variant="ghost"
              size="sm"
              onPress={() => {
                void items.refetch();
                void chart.refetch();
              }}
            >
              Try again
            </Button>
          }
        >
          {`Couldn’t load items or accounts. ${queryError(items.error ?? chart.error)}`}
        </Notice>
      ) : null}
      {!bookId ? <Notice tone="danger">No accounting book yet.</Notice> : null}
      {save.error ? (
        <Notice tone="danger">
          {orderRefusal(
            save.error,
            "The order could not be created. Nothing was recorded.",
          )}
        </Notice>
      ) : null}
      <Button
        block
        size="lg"
        loading={save.isPending}
        disabled={save.isPending || !bookId}
        onPress={() => {
          setSubmitted(true);
          if (unknown || !hasOrderErrors(found)) save.mutate();
        }}
      >
        {unknown ? "Try again" : "Create order"}
      </Button>
    </ScreenShell>
  );
}
