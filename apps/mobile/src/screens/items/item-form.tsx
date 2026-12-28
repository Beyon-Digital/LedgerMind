//! One item as it is typed: its fields, their checks and how it is saved. A new
//! item asks for it a step at a time (`NewItemWizard`); one that exists is a
//! page (`ItemEditorScreen`). Both show these same fields.

import React, { useState } from "react";
import { View } from "react-native";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useRouter } from "expo-router";
import { FormField, NativeHost, NativeSwitch, NText } from "@finops/ui-native";

import { Disclosure } from "../../components/disclosure";
import { SearchPicker } from "../../components/search-picker";
import { RowsSkeleton } from "../../components/skeletons";
import { currencyOptions } from "../../lib/contacts";
import { usePrimaryBook } from "../../lib/finance";
import {
  createStockItem,
  getStockDefaults,
  hsnSacError,
  linkStockItem,
  listStockItems,
  priceError,
  refusalSentence,
  skuError,
  suiteKeys,
  taxCategoryError,
  taxCategorySuggestions,
  trimZeros,
  upsertCatalogItem,
  useAttempt,
  useCan,
  type CatalogItem,
  type StockLink,
} from "../../lib/items";
import { accountOptions, useChart } from "../../lib/pickers";
import { getPreferences } from "../../lib/preferences";
import { stale } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import { CostingMethodSetup } from "../inventory/CostingMethodSetup";
import { Field, InlineError } from "./parts";

export type ItemKind = CatalogItem["item_kind"];
/** The parts of the form, in order. Each error belongs to one. */
export type ItemPart = "what" | "price" | "tax" | "stock";
const PARTS: readonly ItemPart[] = ["what", "price", "tax", "stock"];

export const KINDS = [
  { value: "GOOD", label: "Goods", icon: "package" },
  { value: "SERVICE", label: "Service", icon: "tool" },
] as const;

/** The item and its stock item exist, but linking them failed. */
class StockNotLinked extends Error {
  constructor(
    readonly link: StockLink,
    readonly reason: unknown,
  ) {
    super(reason instanceof Error ? reason.message : "");
  }
}

const ACCOUNT_FIELDS = [
  { key: "inventory", label: "Inventory account", type: "ASSET" },
  { key: "cogs", label: "Cost of goods sold account", type: "EXPENSE" },
  {
    key: "stock_adjustment",
    label: "Stock adjustment account",
    type: "EXPENSE",
  },
] as const;

type AccountKey = (typeof ACCOUNT_FIELDS)[number]["key"];

/** The part of the form a refusal is about, when it names one. */
function refusedPart(error: unknown): ItemPart | null {
  const text = error instanceof Error ? error.message : "";
  if (/invalid_hsn_sac|invalid_tax_category/.test(text)) return "tax";
  if (/account_inactive|chart_of_accounts:|account_missing/.test(text))
    return "stock";
  if (/stock_sku_mismatch|service_cannot_have_stock/.test(text)) return "what";
  return null;
}

export function useItemForm(item: CatalogItem | null) {
  const router = useRouter();
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const can = useCan();
  const keys = suiteKeys(tenant);
  const editing = item !== null;
  const preferences = useQuery({
    queryKey: keys.preferences(),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => getPreferences({ signal }),
  });
  const first = item?.prices[0];
  const [typed, setTyped] = useState({
    sku: item?.sku ?? "",
    label: item?.label ?? "",
    description: item?.description ?? "",
    kind: (item?.item_kind ?? "GOOD") as ItemKind,
    uom: item?.uom_code ?? "",
    hsn: item?.hsn_sac ?? "",
    category: item?.tax_category ?? "",
    /** "" follows the workspace. */
    currency: first?.currency ?? "",
    price: first ? trimZeros(first.unit_price) : "",
    stockId: item?.inv_item_id ?? "",
    tracked: false,
  });
  const set = (patch: Partial<typeof typed>) =>
    setTyped((old) => ({ ...old, ...patch }));
  const { sku, label, description, kind, uom, hsn, category, price, stockId } =
    typed;
  const country = preferences.data?.country;
  const currency = typed.currency || preferences.data?.base_currency || "INR";
  const [picked, setPicked] = useState<Partial<Record<AccountKey, string>>>({});
  const [linkRetry, setLinkRetry] = useState<StockLink | null>(null);
  const [tried, setTried] = useState<readonly ItemPart[]>([]);
  // Counts the times a mistake was found in the folded tax fields: each one
  // opens them, and fixing it leaves them open.
  const [taxAsks, setTaxAsks] = useState(0);
  const attempt = useAttempt("catalog");
  const linkAttempt = useAttempt("catalog-link");

  // Stock codes are in capitals and must equal the item's, so an existing item
  // with a lower case code cannot be tracked from here.
  const needsCapitals = sku.trim() !== sku.trim().toUpperCase();
  const untrackable = editing && needsCapitals;
  const canTrack =
    kind === "GOOD" &&
    !item?.inv_item_id &&
    !untrackable &&
    can("inventory.item.create");
  const tracking = canTrack && typed.tracked;

  const book = usePrimaryBook();
  const bookId = book.data ?? null;
  const defaults = useQuery({
    queryKey: keys.stockDefaults(bookId),
    staleTime: stale.accounts,
    enabled: tracking && bookId != null,
    queryFn: ({ signal }) => getStockDefaults(bookId as string, { signal }),
  });
  const chart = useChart();
  const account = (key: AccountKey): string =>
    picked[key] ?? defaults.data?.accounts[key]?.account_id ?? "";
  const stockItems = useQuery({
    queryKey: keys.stockItems(),
    staleTime: stale.accounts,
    enabled: editing && kind === "GOOD",
    queryFn: ({ signal }) => listStockItems({ signal }),
  });

  const errors = {
    sku:
      skuError(sku) ??
      (tracking && needsCapitals
        ? "Use capital letters for the code of an item you track in stock, for example WID-1."
        : null),
    label: label.trim() ? null : "Enter a name.",
    price: priceError(price),
    hsn: hsnSacError(hsn),
    category: taxCategoryError(category),
    unit:
      tracking && !uom.trim()
        ? "Enter the unit the stock is counted in, for example EA or KG."
        : null,
    accounts:
      tracking && ACCOUNT_FIELDS.some((f) => !account(f.key))
        ? "Choose all three accounts."
        : null,
  };
  const wrong: Record<ItemPart, boolean> = {
    what: Boolean(errors.sku ?? errors.label),
    price: Boolean(errors.price),
    tax: Boolean(errors.hsn ?? errors.category),
    stock: Boolean(errors.unit ?? errors.accounts),
  };

  const leave = () =>
    router.canGoBack() ? router.back() : router.replace("/items" as never);
  const refresh = () => client.invalidateQueries({ queryKey: keys.root });

  const save = useMutation({
    meta: { success: "Item saved" },
    mutationFn: async () => {
      const key = attempt.key();
      const saved = await upsertCatalogItem(
        {
          sku: sku.trim(),
          label: label.trim(),
          description,
          item_kind: kind,
          uom_code: uom.trim().toUpperCase() || undefined,
          hsn_sac: hsn.trim(),
          tax_category: category.trim(),
          price: price.trim()
            ? { currency, unit_price: price.trim() }
            : undefined,
        },
        key,
      );
      const link = (inv_item_id: string | null): StockLink => ({
        catalog_item_id: saved.catalog_item_id,
        inv_item_id,
        expected_version: saved.row_version,
      });
      if (tracking) {
        // The three keys come from one, so a retry replays each step that
        // already happened and carries on from the one that did not.
        const made = await createStockItem(
          {
            sku: sku.trim(),
            name: label.trim(),
            base_uom: uom.trim().toUpperCase(),
            inventory_account_id: account("inventory"),
            cogs_account_id: account("cogs"),
            adjustment_account_id: account("stock_adjustment"),
          },
          `${key}-stock`,
        );
        try {
          await linkStockItem(link(made), `${key}-link`);
        } catch (reason) {
          throw new StockNotLinked(link(made), reason);
        }
        return;
      }
      const wanted = kind === "GOOD" ? stockId || null : null;
      if (wanted !== (item?.inv_item_id ?? null)) {
        await linkStockItem(link(wanted), `${key}-link`);
      }
    },
    onSuccess: async () => {
      attempt.settle();
      await refresh();
      leave();
    },
    onError: async (reason) => {
      if (reason instanceof StockNotLinked) {
        attempt.settle(reason.reason);
        setLinkRetry(reason.link);
        await refresh();
      } else {
        attempt.settle(reason);
      }
    },
  });
  const relink = useMutation({
    meta: { success: "Item linked to stock" },
    mutationFn: (link: StockLink) => linkStockItem(link, linkAttempt.key()),
    onSuccess: async () => {
      linkAttempt.settle();
      await refresh();
      leave();
    },
    onError: (reason) => linkAttempt.settle(reason),
  });
  const failed =
    relink.error ??
    (save.error instanceof StockNotLinked ? save.error.reason : save.error);
  const sentence = failed
    ? refusalSentence(failed, "The item could not be saved.")
    : null;

  /** From now on the mistakes in these parts are shown. */
  const show = (...parts: readonly ItemPart[]) => {
    setTried((old) => [...new Set([...old, ...parts])]);
    if (parts.includes("tax") && wrong.tax) setTaxAsks((n) => n + 1);
  };
  const shown = (part: ItemPart, problem: string | null) =>
    tried.includes(part) ? problem : null;

  return {
    item,
    editing,
    ...typed,
    set,
    country,
    currency,
    untrackable,
    canTrack,
    tracking,
    bookId,
    defaults,
    chart,
    stockItems,
    account,
    setAccount: (key: AccountKey, id: string) =>
      setPicked((old) => ({ ...old, [key]: id })),
    errors: {
      sku: shown("what", errors.sku),
      label: shown("what", errors.label),
      price: shown("price", errors.price),
      hsn: shown("tax", errors.hsn),
      category: shown("tax", errors.category),
      unit: shown("stock", errors.unit),
      accounts: shown("stock", errors.accounts),
    },
    wrong,
    show,
    taxAsks,
    maySave: can("commercial.catalog.upsert"),
    saving: save.isPending || relink.isPending,
    /** The item is saved and waits for its stock item: only that is left. */
    unlinked: linkRetry !== null,
    problem: linkRetry
      ? `Stock item created, not linked. ${sentence ?? ""}`.trim()
      : sentence,
    forget: save.reset,
    link: () => {
      if (linkRetry) relink.mutate(linkRetry);
    },
    /** Saves, or says through `go` which part is wrong. */
    submit: (go?: (part: ItemPart) => void) => {
      show(...PARTS);
      save.reset();
      const bad = PARTS.find((part) => wrong[part]);
      if (bad) return go?.(bad);
      save.mutate(undefined, {
        onError: (reason) => {
          const part = refusedPart(reason);
          if (part) go?.(part);
        },
      });
    },
  };
}

export type ItemForm = ReturnType<typeof useItemForm>;

export function NameAndCode({ form }: { form: ItemForm }): React.JSX.Element {
  return (
    <>
      <Field
        label="Name"
        value={form.label}
        onChangeText={(label) => form.set({ label })}
        maxLength={255}
        error={form.errors.label}
      />
      <Field
        label="Code"
        value={form.sku}
        onChangeText={(sku) => form.set({ sku })}
        editable={!form.editing}
        maxLength={63}
        autoCapitalize="characters"
        error={form.errors.sku}
      />
    </>
  );
}

export function DescriptionField({
  form,
}: {
  form: ItemForm;
}): React.JSX.Element {
  return (
    <Field
      label="Description"
      value={form.description}
      onChangeText={(description) => form.set({ description })}
      multiline
    />
  );
}

function UnitField({
  form,
  error,
}: {
  form: ItemForm;
  error?: string | null;
}): React.JSX.Element {
  return (
    <Field
      label="Unit"
      value={form.uom}
      onChangeText={(uom) => form.set({ uom })}
      autoCapitalize="characters"
      maxLength={31}
      placeholder="EA, KG or HOUR"
      error={error}
    />
  );
}

export function PriceFields({ form }: { form: ItemForm }): React.JSX.Element {
  return (
    <>
      <Field
        label={`Default price (${form.currency})`}
        value={form.price}
        onChangeText={(price) => form.set({ price })}
        keyboardType="decimal-pad"
        placeholder="Optional"
        error={form.errors.price}
      />
      <FormField label="Currency">
        <SearchPicker
          label="Currency"
          value={form.currency}
          placeholder="Currency"
          options={currencyOptions(form.currency)}
          onChange={(currency) => form.set({ currency })}
        />
      </FormField>
      {/* The page has one unit field, so what stock says of it shows here. */}
      <UnitField form={form} error={form.editing ? form.errors.unit : null} />
    </>
  );
}

const CATEGORY_WORDS: Record<string, string> = {
  "capital-goods": "Capital goods",
  "nil-rated": "Nil rated",
  "zero-rated": "Zero rated",
  "non-gst": "Non-GST",
};

/** "GST 18%" for `gst-18`, "Exempt" for `exempt`. */
export function categoryWords(category: string): string {
  const rate = /^gst-(\d+)$/.exec(category)?.[1];
  if (rate) return `GST ${rate}%`;
  return (
    CATEGORY_WORDS[category] ??
    category.charAt(0).toUpperCase() + category.slice(1)
  );
}

/** Not a category: the choice that lets one of your own be typed. */
const OWN = "own category";

export const codeLabel = (kind: ItemKind): string =>
  kind === "SERVICE" ? "SAC code" : "HSN code";

export function TaxFields({ form }: { form: ItemForm }): React.JSX.Element {
  const offered = taxCategorySuggestions(form.country);
  // One of the known names is shown as such in any country.
  const [typing, setTyping] = useState(
    form.category !== "" &&
      !taxCategorySuggestions("IN").includes(form.category),
  );
  const known =
    typing || !form.category || offered.includes(form.category)
      ? offered
      : [form.category, ...offered];
  return (
    <>
      <Field
        label={codeLabel(form.kind)}
        value={form.hsn}
        onChangeText={(hsn) => form.set({ hsn })}
        keyboardType="number-pad"
        maxLength={8}
        placeholder="4, 6 or 8 digits"
        error={form.errors.hsn}
      />
      <FormField label="Tax category">
        <SearchPicker
          label="Tax category"
          value={typing ? OWN : form.category}
          placeholder="Not set"
          clearLabel="Not set"
          options={[
            ...known.map((value) => ({ value, label: categoryWords(value) })),
            { value: OWN, label: "Another category" },
          ]}
          onChange={(next) => {
            setTyping(next === OWN);
            form.set({ category: next === OWN ? "" : next });
          }}
        />
      </FormField>
      {typing ? (
        <Field
          label="Category code"
          value={form.category}
          onChangeText={(category) => form.set({ category })}
          autoCapitalize="none"
          autoCorrect={false}
          maxLength={31}
          error={form.errors.category}
        />
      ) : null}
    </>
  );
}

/** The tax fields where most items need none: folded, unless one is filled in. */
export function FoldedTax({ form }: { form: ItemForm }): React.JSX.Element {
  return (
    <Disclosure
      key={form.taxAsks}
      label="Tax"
      defaultOpen={form.taxAsks > 0 || Boolean(form.hsn || form.category)}
    >
      <TaxFields form={form} />
    </Disclosure>
  );
}

/** Whether stock is kept, and the accounts it moves. */
export function StockFields({ form }: { form: ItemForm }): React.JSX.Element {
  // Asked for here only when it was not given with the price.
  const [askUnit] = useState(!form.uom.trim());
  const loading = form.defaults.isLoading || form.chart.isLoading;
  const loadError = form.defaults.error ?? form.chart.error;
  const { stockId } = form;

  const stockOptions = (form.stockItems.data ?? []).map((s) => ({
    value: s.item_id,
    label: s.name,
    subtitle: s.sku,
  }));
  if (stockId && !stockOptions.some((o) => o.value === stockId)) {
    stockOptions.unshift({
      value: stockId,
      label: form.item?.stock_name ?? "Stock item",
      subtitle: form.item?.sku ?? "",
    });
  }

  return (
    <View>
      {form.canTrack ? (
        <NativeHost fit style={{ marginBottom: 14 }}>
          <NativeSwitch
            label="Track stock"
            value={form.tracked}
            onValueChange={(tracked) => form.set({ tracked })}
            disabled={form.unlinked}
          />
        </NativeHost>
      ) : null}
      {form.tracking && loading ? (
        <RowsSkeleton label="Loading accounts" />
      ) : null}
      {form.tracking && !loading ? (
        <>
          <InlineError message={loadError ? queryError(loadError) : null} />
          {askUnit && !form.editing ? (
            <UnitField form={form} error={form.errors.unit} />
          ) : null}
          {ACCOUNT_FIELDS.map((field) => (
            <FormField key={field.key} label={field.label}>
              <SearchPicker
                label={field.label}
                value={form.account(field.key)}
                placeholder="Choose an account"
                options={accountOptions(form.chart.data ?? [], [field.type])}
                onChange={(id) => form.setAccount(field.key, id)}
              />
            </FormField>
          ))}
          <InlineError message={form.errors.accounts} />
          {form.defaults.data?.costing_policy === null && form.bookId ? (
            <CostingMethodSetup bookId={form.bookId} />
          ) : null}
        </>
      ) : null}
      {form.untrackable && !form.item?.inv_item_id ? (
        <NText variant="small" color="secondary">
          Lowercase codes can&apos;t be tracked in stock.
        </NText>
      ) : null}
      {form.editing && !form.tracking ? (
        <FormField label="Stock item">
          <SearchPicker
            label="Stock item"
            value={stockId}
            placeholder="Not tracked in stock"
            clearLabel="Not tracked in stock"
            options={stockOptions}
            onChange={(id) => form.set({ stockId: id })}
          />
        </FormField>
      ) : null}
    </View>
  );
}

/** What was said about stock, for the last step. */
export function stockAnswers(
  form: ItemForm,
): { label: string; value: string }[] {
  if (!form.tracking) return [{ label: "Tracked", value: "No" }];
  return [
    { label: "Tracked", value: "Yes" },
    ...ACCOUNT_FIELDS.map(({ key, label }) => ({
      label: label.replace(/ account$/, ""),
      value:
        form.chart.data?.find((a) => a.id === form.account(key))
          ?.account_name ??
        form.defaults.data?.accounts[key]?.account_name ??
        "",
    })),
  ];
}
