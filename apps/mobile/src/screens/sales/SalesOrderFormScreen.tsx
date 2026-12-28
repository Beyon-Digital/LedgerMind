//! A new sales order, or the edit of a draft (`?edit=`), a question at a time.
//! Saving keeps a draft; it is confirmed from the order screen.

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
import { RowsSkeleton } from "../../components/skeletons";
import { Wizard, WizardReview, type WizardStep } from "../../components/wizard";
import { useBaseCurrency } from "../../lib/base-currency";
import { usePrimaryBook } from "../../lib/finance";
import {
  listActiveItems,
  listWarehouses,
  suiteKeys,
  type CatalogItem,
} from "../../lib/items";
import { usePartyOptions } from "../../lib/pickers";
import { decimalMoney, isPositive, parseDec } from "../../lib/purchase-orders";
import { stale } from "../../lib/query";
import {
  getSalesOrder,
  salesOrderKeys,
  type SalesOrderDetail,
} from "../../lib/sales";
import {
  blankSalesLine,
  createSalesOrder,
  salesFormOf,
  salesLineAmount,
  salesOrderTotal,
  updateSalesOrder,
  validateSalesOrder,
  type SalesLineDraft,
  type SalesOrderForm,
} from "../../lib/sales-order-form";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { todayIsoDate } from "../money/model";
import { FormLines, LineSheet } from "../money/FormLines";
import { Field } from "../purchases/shared";
import { useSalesCommand } from "./parts";

type StepKey = "who" | "when" | "lines" | "stock" | "more";

/** The step a refusal is about, by the server's reason. */
const REFUSED_AT: readonly (readonly [RegExp, StepKey])[] = [
  [/party_not_customer|party_inactive/, "who"],
  [/warehouse_required_to_reserve|warehouse_inactive/, "stock"],
  [
    /lines_required|too_many_lines|catalog_item_inactive|discount_|uom_not_convertible|qty_not_exact/,
    "lines",
  ],
  [/sales_orders:(?![0-9a-f]{8}-)/i, "more"],
];

function refusedAt(reason: unknown): StepKey | undefined {
  if (!(reason instanceof Error)) return undefined;
  const code = "code" in reason ? String(reason.code) : "";
  return REFUSED_AT.find(([about]) =>
    about.test(`${code} ${reason.message}`),
  )?.[1];
}

/** Nothing has been written on it. */
const isBlank = (line: SalesLineDraft): boolean =>
  !line.itemId &&
  !line.description.trim() &&
  !line.unitPrice.trim() &&
  !line.discount.trim() &&
  !line.uom.trim();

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
        <RowsSkeleton label="Loading the order" />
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
  const [step, setStep] = useState<string>("who");
  /** The steps that were tried: only those say what is missing. */
  const [tried, setTried] = useState<ReadonlySet<string>>(new Set());
  /** The line in the sheet. It stays set while the sheet slides away. */
  const [sheet, setSheet] = useState({ at: 0, open: false });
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
    words: (reason) => {
      // The words are the shared ones; this only goes to where they apply.
      const at = refusedAt(reason);
      if (at) setStep(at);
      return null;
    },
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
  const wrong: Record<StepKey, boolean> = {
    who: Boolean(found.customer),
    when: Boolean(found.orderDate),
    lines: found.lines.some(Boolean),
    stock: Boolean(found.warehouse),
    more: Boolean(found.reference || found.memo),
  };
  const said = (at: StepKey, error?: string) =>
    tried.has(at) ? error : undefined;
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

  const line = form.lines[sheet.at];
  const lineErrors = tried.has("lines") ? found.lines[sheet.at] : undefined;
  const n = sheet.at + 1;
  const lineAmount = line ? salesLineAmount(line) : null;
  // The one blank line a new form starts with is no line yet.
  const noLines = form.lines.length === 1 && isBlank(form.lines[0]!);
  // The line being written is judged when its sheet is put away.
  const writing = (index: number) => sheet.open && index === sheet.at;
  const rows = (noLines ? [] : form.lines).map((l, index) => {
    const amount = salesLineAmount(l);
    const discount = parseDec(l.discount);
    const problem = writing(index)
      ? undefined
      : Object.values(found.lines[index] ?? {}).find(Boolean);
    return {
      key: l.rowId,
      title: l.description.trim() || l.itemName || `Line ${index + 1}`,
      detail: [
        `${l.quantity.trim()}${l.uom.trim() ? ` ${l.uom.trim()}` : ""} × ${money(l.unitPrice)}`,
        discount && isPositive(discount) ? `${l.discount.trim()}% off` : null,
      ]
        .filter(Boolean)
        .join(" · "),
      amount: amount ? money(decimalMoney(amount)) : null,
      problem,
    };
  });
  const closeLine = () => {
    setSheet((s) => ({ ...s, open: false }));
    // An added line that was left blank was not wanted.
    if (!locked && line && isBlank(line) && form.lines.length > 1)
      patch({ lines: form.lines.filter((l) => l.rowId !== line.rowId) });
  };

  const active = (warehouses.data ?? []).filter(
    (w) => w.lifecycle === "ACTIVE",
  );
  // With no warehouse there is nothing to choose or to reserve at.
  const stocked =
    !warehouses.data ||
    active.length > 0 ||
    form.warehouseId !== "" ||
    form.reserveStock;
  const warehouse = warehouses.data?.find(
    (w) => w.warehouse_id === form.warehouseId,
  );
  const warehouseOptions = active.map((w) => ({
    value: w.warehouse_id,
    label: w.name,
  }));
  if (form.warehouseId && !active.some((w) => w === warehouse))
    warehouseOptions.unshift({
      value: form.warehouseId,
      label: warehouse?.name ?? "Chosen warehouse",
    });
  const unread = (what: string, query: typeof items | typeof warehouses) =>
    query.isError ? (
      <Notice
        tone="danger"
        action={
          <Button
            variant="ghost"
            size="sm"
            onPress={() => void query.refetch()}
          >
            Try again
          </Button>
        }
      >
        {`Couldn’t load ${what}. ${queryError(query.error)}`}
      </Notice>
    ) : null;

  const steps: WizardStep[] = [
    {
      key: "who",
      title: "Who is it for?",
      content: (
        <Field
          label="Customer"
          error={said("who", found.customer)}
          disabled={locked}
        >
          <SearchPicker
            label="Customer"
            placeholder="Choose a customer"
            value={form.partyId}
            options={customerOptions}
            onChange={(partyId) => patch({ partyId })}
          />
        </Field>
      ),
    },
    {
      key: "when",
      title: "When is it for?",
      content: (
        <View>
          <Field
            label="Order date"
            error={said("when", found.orderDate)}
            disabled={locked}
          >
            <DateField
              label="Order date"
              value={form.orderDate}
              onChange={(orderDate) => patch({ orderDate })}
              disabled={locked}
            />
          </Field>
          <Field label="Delivery wanted by" disabled={locked}>
            <DateField
              label="Delivery wanted by"
              placeholder="No date"
              value={form.requestedDate}
              onChange={(requestedDate) => patch({ requestedDate })}
              disabled={locked}
              required={false}
            />
          </Field>
        </View>
      ),
    },
    {
      key: "lines",
      title: "What are they buying?",
      content: (
        <>
          <FormLines
            lines={rows.filter(
              (_, index) => !writing(index) || !isBlank(form.lines[index]!),
            )}
            disabled={locked}
            onOpen={(at) => setSheet({ at, open: true })}
            onAdd={() => {
              if (!noLines)
                patch({
                  lines: [...form.lines, blankSalesLine(rowIds.current++)],
                });
              // What a new line still needs is not a mistake yet.
              setTried((all) => new Set([...all].filter((k) => k !== "lines")));
              setSheet({ at: noLines ? 0 : form.lines.length, open: true });
            }}
            total={total ? { label: "Order total", value: money(total) } : null}
          />
          {noLines && tried.has("lines") ? (
            <Notice tone="danger">Add at least one line.</Notice>
          ) : null}
          {unread("items", items)}
        </>
      ),
    },
    ...(stocked
      ? [
          {
            key: "stock",
            title: "Where does it ship from?",
            optional: true,
            content: (
              <>
                <Field
                  label="Warehouse"
                  error={said("stock", found.warehouse)}
                  disabled={locked}
                >
                  <SearchPicker
                    label="Warehouse"
                    placeholder="No warehouse"
                    clearLabel="No warehouse"
                    value={form.warehouseId}
                    options={warehouseOptions}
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
                {unread("warehouses", warehouses)}
              </>
            ),
          },
        ]
      : []),
    {
      key: "more",
      title: "Anything to add?",
      optional: true,
      content: (
        <View>
          {text(
            "Customer's reference",
            form.reference,
            (reference) => patch({ reference }),
            said("more", found.reference),
          )}
          {text(
            "Note",
            form.memo,
            (memo) => patch({ memo }),
            said("more", found.memo),
          )}
        </View>
      ),
    },
    {
      key: "check",
      title: "All correct?",
      ready: Boolean(bookId),
      content: (
        <>
          <WizardReview
            disabled={save.pending}
            onEdit={(key) => {
              if (!save.unknown) save.clear();
              setStep(key);
            }}
            groups={[
              {
                step: "who",
                title: "Customer",
                rows: [
                  {
                    label: "Name",
                    value: customerOptions.find((c) => c.value === form.partyId)
                      ?.label,
                  },
                ],
              },
              {
                step: "when",
                title: "Dates",
                rows: [
                  {
                    label: "Ordered",
                    value: form.orderDate && shortDate(form.orderDate),
                  },
                  {
                    label: "Wanted by",
                    value: form.requestedDate && shortDate(form.requestedDate),
                  },
                ],
              },
              {
                step: "lines",
                title: "Lines",
                rows: rows.map((row, index) => ({
                  // Two lines may say the same.
                  label:
                    rows.length > 1 ? `${index + 1}. ${row.title}` : row.title,
                  value: row.amount ?? row.problem ?? row.detail,
                })),
              },
              ...(stocked
                ? [
                    {
                      step: "stock",
                      title: "Stock",
                      rows: [
                        {
                          label: "Warehouse",
                          value: warehouseOptions.find(
                            (w) => w.value === form.warehouseId,
                          )?.label,
                        },
                        {
                          label: "Reserve when confirmed",
                          value: form.reserveStock ? "Yes" : null,
                        },
                      ],
                    },
                  ]
                : []),
              {
                step: "more",
                title: "Reference and note",
                rows: [
                  { label: "Reference", value: form.reference.trim() },
                  { label: "Note", value: form.memo.trim() },
                ],
              },
            ]}
          />
          {total ? <Kv label="Order total" value={money(total)} /> : null}
        </>
      ),
    },
  ];

  const submit = () => {
    save.clear();
    if (save.unknown) return save.start();
    setTried(new Set(Object.keys(wrong)));
    const first = steps.find(({ key }) => wrong[key as StepKey]);
    if (first) setStep(first.key);
    else save.start();
  };

  return (
    <>
      <Wizard
        title={draft ? "Edit sales order" : "New sales order"}
        steps={steps}
        step={step}
        onStep={(key) => {
          if (!save.unknown) save.clear();
          setStep(key);
        }}
        onNext={(from) => {
          setTried((all) => new Set([...all, from]));
          return !wrong[from as StepKey];
        }}
        finish={{
          label: save.unknown
            ? "Try again"
            : draft
              ? "Save changes"
              : "Create order",
          onPress: submit,
        }}
        pending={save.pending}
        error={
          save.error ??
          (!bookId && !book.isLoading ? "No accounting book yet." : null)
        }
        errorTone={save.unknown ? "warning" : "danger"}
      />

      <LineSheet
        open={sheet.open}
        title={`Line ${n}`}
        onClose={closeLine}
        onDone={() => {
          if (!locked && found.lines[sheet.at])
            setTried((all) => new Set([...all, "lines"]));
          else closeLine();
        }}
        onRemove={
          form.lines.length > 1 && !locked && line
            ? () => {
                setSheet((s) => ({ ...s, open: false }));
                patch({
                  lines: form.lines.filter((l) => l.rowId !== line.rowId),
                });
              }
            : undefined
        }
      >
        {line ? (
          <View>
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
            <View style={{ flexDirection: "row", gap: 12 }}>
              <View style={{ flex: 1 }}>
                {text(
                  "Quantity",
                  line.quantity,
                  (quantity) => change(line.rowId, { quantity }),
                  lineErrors?.quantity,
                  true,
                  `Quantity, line ${n}`,
                )}
              </View>
              <View style={{ flex: 1 }}>
                {text(
                  "Unit",
                  line.uom,
                  (uom) => change(line.rowId, { uom }),
                  lineErrors?.uom,
                  false,
                  `Unit, line ${n}`,
                )}
              </View>
            </View>
            <View style={{ flexDirection: "row", gap: 12 }}>
              <View style={{ flex: 1 }}>
                {text(
                  currency ? `Unit price (${currency})` : "Unit price",
                  line.unitPrice,
                  (unitPrice) => change(line.rowId, { unitPrice }),
                  lineErrors?.unitPrice,
                  true,
                  `Unit price, line ${n}`,
                )}
              </View>
              <View style={{ flex: 1 }}>
                {text(
                  "Discount (%)",
                  line.discount,
                  (discount) => change(line.rowId, { discount }),
                  lineErrors?.discount,
                  true,
                  `Discount, line ${n}`,
                )}
              </View>
            </View>
            {line.stock ? (
              <NText variant="small" color={colors.textTertiary}>
                Tracked in stock
              </NText>
            ) : null}
            {lineAmount ? (
              <Kv label="Line total" value={money(decimalMoney(lineAmount))} />
            ) : null}
          </View>
        ) : null}
      </LineSheet>
    </>
  );
}
