//! Create or edit one item. The code is the item's key, so it cannot change
//! once the item exists. Goods can be tracked in stock from here.

import React, { useState } from "react";
import { View } from "react-native";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useLocalSearchParams, useRouter } from "expo-router";
import {
  Button,
  EmptyState,
  ErrorState,
  FilterChips,
  FormField,
  NativeHost,
  NativeSwitch,
  Notice,
  NText,
  Segmented,
} from "@finops/ui-native";

import { AskCopilotButton } from "../../components/ask-copilot-button";
import { Disclosure } from "../../components/disclosure";
import { SearchPicker } from "../../components/search-picker";
import { ScreenShell } from "../../components/shell";
import { currencyOptions } from "../../lib/contacts";
import { usePrimaryBook } from "../../lib/finance";
import {
  createStockItem,
  findCatalogItem,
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
import { Field, InlineError, Loading } from "./parts";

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

function ItemForm({ item }: { item: CatalogItem | null }): React.JSX.Element {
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
  const [sku, setSku] = useState(item?.sku ?? "");
  const [label, setLabel] = useState(item?.label ?? "");
  const [description, setDescription] = useState(item?.description ?? "");
  const [kind, setKind] = useState<"GOOD" | "SERVICE">(
    item?.item_kind ?? "GOOD",
  );
  const [uom, setUom] = useState(item?.uom_code ?? "");
  const [hsn, setHsn] = useState(item?.hsn_sac ?? "");
  const [category, setCategory] = useState(item?.tax_category ?? "");
  const first = item?.prices[0];
  const [chosenCurrency, setCurrency] = useState(first?.currency ?? "");
  const currency = chosenCurrency || preferences.data?.base_currency || "INR";
  const [price, setPrice] = useState(first ? trimZeros(first.unit_price) : "");
  const [stockId, setStockId] = useState(item?.inv_item_id ?? "");
  const [tracked, setTracked] = useState(false);
  const [picked, setPicked] = useState<Partial<Record<AccountKey, string>>>({});
  const [linkRetry, setLinkRetry] = useState<StockLink | null>(null);
  const [submitted, setSubmitted] = useState(false);
  // Counts the times something asked for the folded fields: each one opens them.
  const [unfold, setUnfold] = useState(0);
  const attempt = useAttempt("catalog");
  const linkAttempt = useAttempt("catalog-link");

  const hasDetails = Boolean(
    item?.description || item?.hsn_sac || item?.tax_category || item?.uom_code,
  );
  // Stock codes are in capitals and must equal the item's, so an existing item
  // with a lower case code cannot be tracked from here.
  const needsCapitals = sku.trim() !== sku.trim().toUpperCase();
  const untrackable = editing && needsCapitals;
  const canTrack =
    kind === "GOOD" &&
    !item?.inv_item_id &&
    !untrackable &&
    can("inventory.item.create");
  const tracking = canTrack && tracked;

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
  const invalid = Object.values(errors).some(Boolean);
  const show = (problem: string | null) => (submitted ? problem : null);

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

  const stockOptions = (stockItems.data ?? []).map((s) => ({
    value: s.item_id,
    label: s.name,
    subtitle: s.sku,
  }));
  if (stockId && !stockOptions.some((o) => o.value === stockId)) {
    stockOptions.unshift({
      value: stockId,
      label: item?.stock_name ?? "Stock item",
      subtitle: item?.sku ?? "",
    });
  }

  return (
    <View>
      <AskCopilotButton
        record={
          item
            ? { kind: "item", id: item.catalog_item_id, label: item.label }
            : null
        }
      />
      <FormField label="Kind">
        <Segmented<"GOOD" | "SERVICE">
          value={kind}
          onChange={setKind}
          options={[
            { value: "GOOD", label: "Goods", icon: "package" },
            { value: "SERVICE", label: "Service", icon: "tool" },
          ]}
        />
      </FormField>
      <Field
        label="Code"
        value={sku}
        onChangeText={setSku}
        editable={!editing}
        maxLength={63}
        autoCapitalize="characters"
        error={show(errors.sku)}
      />
      <Field
        label="Name"
        value={label}
        onChangeText={setLabel}
        maxLength={255}
        error={show(errors.label)}
      />
      <Field
        label={`Default price (${currency})`}
        value={price}
        onChangeText={setPrice}
        keyboardType="decimal-pad"
        error={show(errors.price)}
      />
      <Disclosure
        key={unfold}
        label="More details"
        defaultOpen={hasDetails || unfold > 0}
      >
        <Field
          label="Description"
          value={description}
          onChangeText={setDescription}
          multiline
        />
        <Field
          label={kind === "SERVICE" ? "SAC code" : "HSN code"}
          value={hsn}
          onChangeText={setHsn}
          keyboardType="number-pad"
          maxLength={8}
          placeholder="4/6/8 digits"
          error={show(errors.hsn)}
        />
        <Field
          label="Tax category"
          value={category}
          onChangeText={setCategory}
          autoCapitalize="none"
          maxLength={31}
          error={show(errors.category)}
        />
        <View style={{ marginBottom: 14 }}>
          <FilterChips
            value={category}
            onChange={setCategory}
            options={taxCategorySuggestions(preferences.data?.country).map(
              (value) => ({ value, label: value, icon: "tax" as const }),
            )}
          />
        </View>
        <Field
          label="Unit"
          value={uom}
          onChangeText={setUom}
          autoCapitalize="characters"
          maxLength={31}
          error={show(errors.unit)}
        />
        <FormField label="Currency">
          <SearchPicker
            label="Currency"
            value={currency}
            placeholder="Currency"
            options={currencyOptions(currency)}
            onChange={setCurrency}
          />
        </FormField>
      </Disclosure>

      {canTrack ? (
        <View style={{ gap: 8, marginVertical: 12 }}>
          <NativeHost fit>
            <NativeSwitch
              label="Track stock"
              value={tracked}
              onValueChange={(on) => {
                setTracked(on);
                if (on) setUnfold((n) => n + 1);
              }}
              disabled={linkRetry !== null}
            />
          </NativeHost>
          {tracking ? (
            defaults.isLoading || chart.isLoading ? (
              <Loading />
            ) : (
              <View>
                <InlineError
                  message={
                    defaults.error || chart.error
                      ? queryError(defaults.error ?? chart.error)
                      : null
                  }
                />
                {ACCOUNT_FIELDS.map((field) => (
                  <FormField key={field.key} label={field.label}>
                    <SearchPicker
                      label={field.label}
                      value={account(field.key)}
                      placeholder="Choose an account"
                      options={accountOptions(chart.data ?? [], [field.type])}
                      onChange={(value) =>
                        setPicked((p) => ({ ...p, [field.key]: value }))
                      }
                    />
                  </FormField>
                ))}
                <InlineError message={show(errors.accounts)} />
                {defaults.data?.costing_policy === null && bookId ? (
                  <CostingMethodSetup bookId={bookId} />
                ) : null}
              </View>
            )
          ) : null}
        </View>
      ) : null}
      {kind === "GOOD" && !item?.inv_item_id && untrackable ? (
        <NText variant="small" color="secondary">
          Lowercase codes can&apos;t be tracked in stock.
        </NText>
      ) : null}
      {kind === "GOOD" && editing && !tracking ? (
        <FormField label="Stock item">
          <SearchPicker
            label="Stock item"
            value={stockId}
            placeholder="Not tracked in stock"
            clearLabel="Not tracked in stock"
            options={stockOptions}
            onChange={setStockId}
          />
        </FormField>
      ) : null}

      {linkRetry ? (
        <Notice
          tone="warning"
          action={
            <Button
              variant="secondary"
              size="sm"
              loading={relink.isPending}
              onPress={() => relink.mutate(linkRetry)}
            >
              Link
            </Button>
          }
        >
          {`Stock item created, not linked. ${sentence ?? ""}`.trim()}
        </Notice>
      ) : (
        <InlineError message={sentence} />
      )}
      {can("commercial.catalog.upsert") ? (
        <Button
          block
          loading={save.isPending}
          disabled={save.isPending || linkRetry !== null}
          onPress={() => {
            setSubmitted(true);
            save.reset();
            if (errors.hsn || errors.category || errors.unit)
              setUnfold((n) => n + 1);
            if (!invalid) save.mutate();
          }}
        >
          {editing ? "Save" : "Create item"}
        </Button>
      ) : null}
    </View>
  );
}

export function ItemEditorScreen(): React.JSX.Element {
  const { id } = useLocalSearchParams<{ id: string }>();
  const tenant = useActiveTenant();
  const isNew = !id || id === "new";
  // Reloading starts the form again from what the server holds.
  const [generation, setGeneration] = useState(0);
  const item = useQuery({
    queryKey: suiteKeys(tenant).catalogItem(id ?? "new"),
    staleTime: stale.accounts,
    enabled: !isNew,
    queryFn: ({ signal }) => findCatalogItem(id as string, { signal }),
  });
  const reload = async () => {
    await item.refetch();
    setGeneration((g) => g + 1);
  };

  return (
    <ScreenShell
      route="/items"
      title={isNew ? "New item" : "Edit item"}
      headerActions={
        isNew
          ? []
          : [
              {
                icon: "refresh",
                label: "Refresh",
                onPress: () => void reload(),
              },
            ]
      }
    >
      {isNew ? (
        <ItemForm item={null} />
      ) : item.isPending ? (
        <Loading />
      ) : item.error ? (
        <ErrorState
          title="The item could not be loaded"
          body={queryError(item.error)}
          onRetry={() => void item.refetch()}
        />
      ) : !item.data ? (
        <EmptyState icon="package" title="Item not found." />
      ) : (
        <ItemForm key={`${id}-${generation}`} item={item.data} />
      )}
    </ScreenShell>
  );
}
