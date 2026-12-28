//! A new purchase order in three steps: who it goes to, its lines, and a check.
//! A line whose item is kept in stock needs no account; every other line says
//! where its cost belongs. It is saved as a draft and submitted from the order
//! screen.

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

import { Disclosure } from "../../components/disclosure";
import { SearchPicker } from "../../components/search-picker";
import { ScreenShell } from "../../components/shell";
import { Wizard, WizardReview, type WizardStep } from "../../components/wizard";
import { usePrimaryBook } from "../../lib/finance";
import { listActiveItems, suiteKeys } from "../../lib/items";
import { accountOptions, useChart, usePartyOptions } from "../../lib/pickers";
import { getPreferences } from "../../lib/preferences";
import {
  blankOrderLine,
  createPurchaseOrder,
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
import { LineList, LineSheet, Pair, useLineEditor } from "./lines";
import { Field, Loading } from "./shared";
import { useEntryKey } from "../../lib/attempt-key";

const KINDS = [
  { value: "GOODS", label: "Goods" },
  { value: "SERVICE", label: "Service" },
] as const;

const STEPS = ["vendor", "lines", "review"];

/** The step a refusal is about, when it is about something typed here. */
function refusedStep(error: unknown): string | null {
  if (!isRefusal(error) || !(error instanceof Error)) return null;
  if (
    /party_not_vendor|proc_purchase_orders:(?![0-9a-f]{8}-)/i.test(
      error.message,
    )
  )
    return "vendor";
  return /lines_required|po_line_account_required|account_missing|over_tolerance_invalid|decimal_scale_exceeded/.test(
    error.message,
  )
    ? "lines"
    : null;
}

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

  const rowIds = useRef(0);
  const [values, setValues] = useState<OrderForm>(() => ({
    vendorId: "",
    currency: null,
    reference: "",
    lines: [],
  }));
  const [step, setStep] = useState("vendor");
  /** The steps somebody tried to leave: their mistakes show. */
  const [tried, setTried] = useState<readonly string[]>([]);
  /** The line whose rare fields hold a mistake: they stay open. */
  const [rareLine, setRareLine] = useState<number | null>(null);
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
    onError: (error) => {
      attempt.settle(error);
      const about = refusedStep(error);
      if (about) setStep(about);
    },
  });

  const found = validateOrder(form);
  const editor = useLineEditor({
    lines: form.lines,
    onLines: (next) => setValues((v) => ({ ...v, lines: next(v.lines) })),
    blank: () => blankOrderLine(rowIds.current++),
    untouched: (line) =>
      !line.itemId &&
      !line.description.trim() &&
      !line.unitPrice.trim() &&
      !line.uom.trim() &&
      !line.tolerance.trim() &&
      !line.accountId,
    wrong: (line) => found.lines[form.lines.indexOf(line)] !== undefined,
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

  /** The steps that cannot be left as they are. */
  const wrong = [
    ...(found.vendor || found.currency || found.reference ? ["vendor"] : []),
    ...(form.lines.length === 0 || found.lines.some(Boolean) ? ["lines"] : []),
  ];
  const errors: Partial<typeof found> = tried.includes("vendor") ? found : {};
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

  const showRare = (index: number) => {
    const line = form.lines[index];
    const mistakes = found.lines[index];
    if (line && (mistakes?.uom || mistakes?.tolerance)) setRareLine(line.rowId);
  };
  /** Goes on only from a step that is right. */
  const leaveStep = (from: string): boolean => {
    if (!wrong.includes(from)) return true;
    setTried((before) => [...before, from]);
    const first = found.lines.findIndex(Boolean);
    if (from === "lines" && first >= 0) {
      showRare(first);
      editor.fix(form.lines[first]!.rowId);
    }
    return false;
  };
  const show = (next: string) => {
    // Going on means it was dealt with; going back is to deal with it.
    if (save.isError && !unknown && STEPS.indexOf(next) > STEPS.indexOf(step))
      save.reset();
    setStep(next);
  };
  const vendorName = vendors.find((v) => v.value === form.vendorId)?.label;
  const orderAmount = form.lines.length > 0 && total ? money(total) : null;

  const steps: WizardStep[] = [
    {
      key: "vendor",
      title: "Who are you ordering from?",
      content: (
        <View>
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
        </View>
      ),
    },
    {
      key: "lines",
      title: "What are you ordering?",
      content: (
        <>
          <LineList
            rows={form.lines.map((line, index) => {
              const amount = orderLineAmount(line);
              return {
                rowId: line.rowId,
                title: line.description.trim() || "New line",
                detail: [
                  line.unitPrice.trim()
                    ? `${[line.quantity, line.uom.trim()].filter(Boolean).join(" ")} × ${money(line.unitPrice)}`
                    : null,
                  line.tracked
                    ? "Tracked in stock"
                    : accounts.find((a) => a.value === line.accountId)?.label,
                ]
                  .filter(Boolean)
                  .join(" · "),
                amount: amount ? money(amount) : null,
                unfinished:
                  tried.includes("lines") && found.lines[index] !== undefined,
              };
            })}
            totalLabel="Order total"
            total={orderAmount}
            error={
              tried.includes("lines") && form.lines.length === 0
                ? "Add at least one line."
                : null
            }
            locked={locked}
            onOpen={editor.open}
            onAdd={editor.add}
          />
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
        </>
      ),
    },
    {
      key: "review",
      title: "All correct?",
      ready: !!bookId,
      content: (
        <WizardReview
          disabled={save.isPending}
          onEdit={show}
          groups={[
            {
              step: "vendor",
              title: "Order",
              rows: [
                { label: "Vendor", value: vendorName },
                { label: "Currency", value: currency },
                { label: "Your reference", value: form.reference.trim() },
              ],
            },
            {
              step: "lines",
              title: "Lines",
              rows: [
                ...form.lines.map((line, index) => {
                  const amount = orderLineAmount(line);
                  return {
                    label: `${index + 1}. ${line.description.trim()}`,
                    value: amount ? money(amount) : null,
                  };
                }),
                { label: "Order total", value: orderAmount },
              ],
            },
          ]}
        />
      ),
    },
  ];

  return (
    <>
      <Wizard
        title={title}
        steps={steps}
        step={step}
        onStep={show}
        onNext={leaveStep}
        pending={save.isPending}
        error={
          save.error
            ? orderRefusal(
                save.error,
                "The order could not be created. Nothing was recorded.",
              )
            : bookId
              ? null
              : "No accounting book yet."
        }
        errorTone={unknown ? "warning" : "danger"}
        finish={{
          label: unknown ? "Try again" : "Create order",
          onPress: () => {
            if (unknown || !wrong[0]) {
              save.mutate();
              return;
            }
            setTried(wrong);
            setStep(wrong[0]);
          },
        }}
      />
      <LineSheet
        line={editor.line}
        number={editor.number}
        locked={locked}
        onRemove={editor.remove}
        onClose={editor.close}
        onDone={() => {
          showRare(editor.number - 1);
          editor.done();
        }}
      >
        {(line, n) => {
          const lineErrors =
            editor.checked || tried.includes("lines")
              ? found.lines[n - 1]
              : undefined;
          const amount = orderLineAmount(line);
          const rareOpen = rareLine === line.rowId;
          return (
            <View>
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
              <Pair>
                {text(
                  "Quantity",
                  `Quantity, line ${n}`,
                  line.quantity,
                  (quantity) => change(line.rowId, { quantity }),
                  lineErrors?.quantity,
                  true,
                )}
                {text(
                  currency ? `Unit price (${currency})` : "Unit price",
                  `Unit price, line ${n}`,
                  line.unitPrice,
                  (unitPrice) => change(line.rowId, { unitPrice }),
                  lineErrors?.unitPrice,
                  true,
                )}
              </Pair>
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
                      onChange={(accountId) =>
                        change(line.rowId, { accountId })
                      }
                    />
                  </Field>
                </>
              )}
              <Disclosure
                key={`${line.rowId}:${rareOpen}`}
                label="More details"
                defaultOpen={rareOpen}
              >
                {text(
                  "Unit",
                  `Unit, line ${n}`,
                  line.uom,
                  (uom) => change(line.rowId, { uom }),
                  lineErrors?.uom,
                )}
                {text(
                  "Extra you will accept (%)",
                  `Extra you will accept, line ${n}`,
                  line.tolerance,
                  (tolerance) => change(line.rowId, { tolerance }),
                  lineErrors?.tolerance,
                  true,
                )}
              </Disclosure>
              {amount ? <Kv label="Line total" value={money(amount)} /> : null}
            </View>
          );
        }}
      </LineSheet>
    </>
  );
}
