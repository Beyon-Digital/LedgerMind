//! Create or edit one catalog item: name, kind, unit, HSN or SAC, tax category,
//! a default price and, for goods, the stock item it is tracked as. The SKU is
//! the item's key, so it cannot change after the item exists.

import { useRef, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { indiaTaxRefusal } from "@finops/api-client";
import {
  Button,
  ChoiceTiles,
  Dialog,
  DialogClose,
  DialogContent,
  Disclosure,
  EntityPicker,
  Field,
  InlineError,
  Input,
  Select,
  Textarea,
  type PickerItem,
} from "@finops/ui/primitives";

import {
  linkStockItem,
  listStockItems,
  newAttemptKey,
  suiteKeys,
  upsertCatalogItem,
  type CatalogItem,
} from "../suite/api";
import { contextSearch } from "../../app/copilot-record";
import { navigate } from "../../lib/router";
import { getPreferences } from "../../lib/preferences";
import { stale, workspaceKeys } from "../../lib/query";
import { useActiveTenant } from "../../lib/ui-hooks";
import { CURRENCIES } from "../contacts/partyModel";
import { refusalSentence } from "../inventory/errors";
import { createStockItem, getStockDefaults, stockKeys } from "../inventory/stockApi";
import { usePrimaryBook } from "../../lib/finance";
import { queryError } from "../../lib/ui-hooks";
import {
  INDIA_RATE_OPTIONS,
  hsnSacError,
  rateLabel,
  skuError,
  taxCategoryError,
  taxCategorySuggestions,
  trimPrice,
} from "./itemModel";
import { HsnField } from "./HsnField";
import { ClassificationHistory } from "./Unclassified";
import { useIndia } from "../india/useIndia";
import { StockTracking, resolveAccounts, type StockAccountDraft } from "./StockTracking";

const NO_RATE = "none";

const reasons: ReadonlyArray<[string, string]> = [
  ["invalid_tax_category", "Use a lowercase category such as goods or exempt."],
  ["stock_sku_mismatch", "The stock item's code must be the same as this item's code."],
  ["stock_already_linked", "That stock item is already linked to another item."],
  ["service_cannot_have_stock", "A service cannot be tracked in stock."],
  ["version_conflict", "Someone changed this item. Reload it and try again."],
];
const sentence = (reason: unknown) => {
  const text = reason instanceof Error ? reason.message : "";
  return (
    indiaTaxRefusal(text) ??
    reasons.find(([key]) => text.includes(key))?.[1] ??
    refusalSentence(reason, text || "The item could not be saved.")
  );
};

interface StockChoice extends PickerItem {
  sku: string;
}

interface LinkInput {
  catalog_item_id: string;
  inv_item_id: string;
  expected_version: number;
}

/** The item and its stock item both exist, but linking them failed. The dialog
 * keeps what it needs to retry just the link. */
class StockNotLinked extends Error {
  constructor(
    readonly link: LinkInput,
    reason: unknown,
  ) {
    super(reason instanceof Error ? reason.message : "");
  }
}

export function ItemDialog({
  item,
  open,
  onOpenChange,
}: {
  item: CatalogItem | null;
  open: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  const client = useQueryClient();
  const tenant = useActiveTenant();
  const prefs = useQuery({
    queryKey: workspaceKeys.preferences(tenant),
    queryFn: ({ signal }) => getPreferences({ signal }),
    staleTime: stale.accounts,
    enabled: open,
  });
  const categorySuggestions = taxCategorySuggestions(prefs.data?.country);
  const editing = item !== null;
  const india = useIndia();
  // The dialog is modal, so the Copilot control behind it cannot be reached: the
  // item goes to Copilot from here, in the address (requirement 7.3).
  const askCopilot = () => {
    if (!item) return;
    navigate(
      `/app/ask?${contextSearch({ kind: "item", id: item.catalog_item_id, label: item.label })}`,
    );
  };
  const [sku, setSku] = useState(item?.sku ?? "");
  const [label, setLabel] = useState(item?.label ?? "");
  const [description, setDescription] = useState(item?.description ?? "");
  const [kind, setKind] = useState<"GOOD" | "SERVICE">(item?.item_kind ?? "GOOD");
  const [uom, setUom] = useState(item?.uom_code ?? "");
  const [hsn, setHsn] = useState(item?.hsn_sac ?? "");
  const [category, setCategory] = useState(item?.tax_category ?? "");
  const firstPrice = item?.prices[0];
  const [chosenCurrency, setPriceCurrency] = useState<string | null>(firstPrice?.currency ?? null);
  const priceCurrency = chosenCurrency ?? prefs.data?.base_currency ?? "INR";
  const currencyCodes: string[] = [...CURRENCIES];
  if (!currencyCodes.includes(priceCurrency)) currencyCodes.push(priceCurrency);
  // What starts folded is shown at once when this item already has any of it.
  const [detailsOpen, setDetailsOpen] = useState(
    item !== null &&
      Boolean(item.description || item.hsn_sac || item.tax_category || item.uom_code),
  );
  const [price, setPrice] = useState(firstPrice ? trimPrice(firstPrice.unit_price) : "");
  const [stock, setStock] = useState<StockChoice | null>(
    item?.inv_item_id
      ? { id: item.inv_item_id, label: item.stock_name ?? "Stock item", sku: item.sku }
      : null,
  );
  const [trackStock, setTrackStock] = useState(false);
  const [accountDraft, setAccountDraft] = useState<StockAccountDraft>({});
  const [linkRetry, setLinkRetry] = useState<LinkInput | null>(null);
  const [submitted, setSubmitted] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const key = useRef(newAttemptKey("catalog"));

  // A good that is not yet in stock can be tracked: the stock item is created
  // with this item's code and unit, and linked.
  // Stock codes are in capitals and a stock item's code must equal the item's, so
  // an existing item whose code has lower case letters (the code cannot be edited)
  // cannot be tracked from here.
  const codeNeedsCapitals = sku.trim() !== sku.trim().toUpperCase();
  const untrackableCode = editing && codeNeedsCapitals;
  const canTrack = kind === "GOOD" && !item?.inv_item_id && !untrackableCode;
  const tracking = canTrack && trackStock;
  const book = usePrimaryBook();
  const bookId = book.data ?? null;
  const defaults = useQuery({
    queryKey: stockKeys.defaults(bookId),
    staleTime: stale.accounts,
    enabled: tracking && bookId != null,
    queryFn: ({ signal }) => getStockDefaults(bookId as string, { signal }),
  });
  const accounts = resolveAccounts(accountDraft, defaults.data);

  const errors = {
    sku:
      skuError(sku) ??
      (tracking && codeNeedsCapitals
        ? "Use capital letters for the code of an item you track in stock, for example WID-1."
        : null),
    label: label.trim() ? null : "Enter a name.",
    hsn: hsnSacError(hsn),
    category: taxCategoryError(category),
    price:
      price.trim() && !/^\d{1,20}(\.\d{1,8})?$/.test(price.trim())
        ? "Enter an amount such as 1500 or 1500.50."
        : null,
    unit:
      tracking && !uom.trim()
        ? "Enter the unit the stock is counted in, for example EA or KG."
        : null,
    accounts:
      tracking && !(accounts.inventory && accounts.cogs && accounts.adjustment)
        ? "Choose all three accounts."
        : null,
  };
  const invalid = Object.values(errors).some(Boolean);

  const save = useMutation({
    meta: { success: "Item saved" },
    mutationFn: async () => {
      const saved = await upsertCatalogItem(
        {
          sku: sku.trim(),
          label: label.trim(),
          description,
          item_kind: kind,
          ...(uom.trim() ? { uom_code: uom.trim().toUpperCase() } : {}),
          hsn_sac: hsn.trim(),
          tax_category: category.trim(),
          ...(price.trim() ? { price: { currency: priceCurrency, unit_price: price.trim() } } : {}),
        },
        key.current,
      );
      if (tracking && accounts.inventory && accounts.cogs && accounts.adjustment) {
        // The three keys come from one client key, so a retry replays each step
        // that already happened and carries on from the one that did not.
        const made = await createStockItem(
          {
            sku: sku.trim(),
            name: label.trim(),
            base_uom: uom.trim().toUpperCase(),
            inventory_account_id: accounts.inventory.id,
            cogs_account_id: accounts.cogs.id,
            adjustment_account_id: accounts.adjustment.id,
          },
          `${key.current}-stock`,
        );
        const link: LinkInput = {
          catalog_item_id: saved.catalog_item_id,
          inv_item_id: made.item_id,
          expected_version: saved.row_version,
        };
        try {
          await linkStockItem(link, `${key.current}-link`);
        } catch (reason) {
          throw new StockNotLinked(link, reason);
        }
        return;
      }
      const wanted = kind === "GOOD" ? (stock?.id ?? null) : null;
      if (wanted !== (item?.inv_item_id ?? null)) {
        await linkStockItem(
          {
            catalog_item_id: saved.catalog_item_id,
            inv_item_id: wanted,
            expected_version: saved.row_version,
          },
          newAttemptKey("catalog-link"),
        );
      }
    },
    onSuccess: async () => {
      key.current = newAttemptKey("catalog");
      await client.invalidateQueries({ queryKey: suiteKeys.root() });
      onOpenChange(false);
    },
    onError: async (reason) => {
      setError(sentence(reason));
      if (reason instanceof StockNotLinked) {
        setLinkRetry(reason.link);
        // The item and its stock item exist now: let the lists show them.
        await client.invalidateQueries({ queryKey: suiteKeys.root() });
      }
    },
  });

  const relink = useMutation({
    meta: { success: "Item linked to stock" },
    mutationFn: (link: LinkInput) => linkStockItem(link, newAttemptKey("catalog-link")),
    onSuccess: async () => {
      key.current = newAttemptKey("catalog");
      await client.invalidateQueries({ queryKey: suiteKeys.root() });
      onOpenChange(false);
    },
    onError: (reason) => setError(sentence(reason)),
  });
  const busy = save.isPending || relink.isPending;

  const searchStock = async (q: string, signal: AbortSignal): Promise<StockChoice[]> => {
    const page = await listStockItems({ q: q || undefined, limit: 25 }, { signal });
    return page.items.map((s) => ({ id: s.item_id, label: s.name, detail: s.sku, sku: s.sku }));
  };

  return (
    <Dialog open={open} onOpenChange={(next) => (busy ? undefined : onOpenChange(next))}>
      {open ? (
        <DialogContent
          title={editing ? "Edit item" : "New item"}
          footer={
            <>
              {item ? (
                <Button variant="ghost" disabled={save.isPending} onClick={askCopilot}>
                  Ask Copilot
                </Button>
              ) : null}
              <DialogClose asChild>
                <Button variant="secondary" disabled={busy}>
                  {linkRetry ? "Close" : "Cancel"}
                </Button>
              </DialogClose>
              <Button
                variant="primary"
                type="submit"
                form="item-form"
                disabled={busy || linkRetry !== null}
              >
                {save.isPending ? "Saving…" : editing ? "Save" : "Create item"}
              </Button>
            </>
          }
        >
          <form
            id="item-form"
            noValidate
            className="flex flex-col gap-4"
            onSubmit={(e) => {
              e.preventDefault();
              e.stopPropagation();
              setSubmitted(true);
              setError(null);
              if (errors.hsn || errors.category || errors.unit) setDetailsOpen(true);
              if (!invalid) save.mutate();
            }}
          >
            <div className="flex flex-col gap-2">
              <span aria-hidden="true" className="text-sm font-medium text-text">
                Kind
              </span>
              <ChoiceTiles<"GOOD" | "SERVICE">
                layout="bar"
                label="Kind"
                value={kind}
                onChange={setKind}
                options={[
                  { value: "GOOD", label: "Goods", icon: "package" },
                  { value: "SERVICE", label: "Service", icon: "tool" },
                ]}
                className="grid-cols-2 md:grid-cols-2 lg:grid-cols-2"
              />
            </div>
            <Field label="Code" required error={submitted ? errors.sku : null}>
              {(c) => (
                <Input
                  {...c}
                  value={sku}
                  disabled={editing}
                  maxLength={63}
                  onChange={(e) => setSku(e.target.value)}
                />
              )}
            </Field>
            <Field label="Name" required error={submitted ? errors.label : null}>
              {(c) => (
                <Input
                  {...c}
                  value={label}
                  maxLength={255}
                  onChange={(e) => setLabel(e.target.value)}
                />
              )}
            </Field>
            <Field
              label={`Default price (${priceCurrency})`}
              error={submitted ? errors.price : null}
            >
              {(c) => (
                <Input
                  {...c}
                  inputMode="decimal"
                  className="tabular-nums"
                  value={price}
                  onChange={(e) => setPrice(e.target.value)}
                />
              )}
            </Field>
            <Disclosure
              key={detailsOpen ? "open" : "folded"}
              summary="More details"
              defaultOpen={detailsOpen}
            >
              <Field label="Description">
                {(c) => (
                  <Textarea
                    {...c}
                    value={description}
                    onChange={(e) => setDescription(e.target.value)}
                  />
                )}
              </Field>
              <div className="grid gap-4 sm:grid-cols-2">
                {india.visible ? (
                  <HsnField
                    value={hsn}
                    kind={kind}
                    onChange={setHsn}
                    error={submitted ? errors.hsn : null}
                    disabled={busy}
                  />
                ) : (
                  <Field
                    label={kind === "SERVICE" ? "SAC code" : "HSN code"}
                    error={submitted ? errors.hsn : null}
                  >
                    {(c) => (
                      <Input
                        {...c}
                        inputMode="numeric"
                        className="tabular-nums"
                        value={hsn}
                        maxLength={8}
                        placeholder="4/6/8 digits"
                        onChange={(e) => setHsn(e.target.value)}
                      />
                    )}
                  </Field>
                )}
                {india.visible ? (
                  <Field label="GST rate" error={submitted ? errors.category : null}>
                    {(c) => (
                      <Select
                        id={c.id}
                        aria-describedby={c["aria-describedby"]}
                        value={category || NO_RATE}
                        onValueChange={(next) => setCategory(next === NO_RATE ? "" : next)}
                        options={[
                          { value: NO_RATE, label: "Not set" },
                          ...INDIA_RATE_OPTIONS,
                          ...(category && !INDIA_RATE_OPTIONS.some((o) => o.value === category)
                            ? [{ value: category, label: rateLabel(category) }]
                            : []),
                        ]}
                      />
                    )}
                  </Field>
                ) : (
                  <Field label="Tax category" error={submitted ? errors.category : null}>
                    {(c) => (
                      <>
                        <Input
                          {...c}
                          list="tax-category-options"
                          value={category}
                          maxLength={31}
                          onChange={(e) => setCategory(e.target.value)}
                        />
                        <datalist id="tax-category-options">
                          {categorySuggestions.map((s) => (
                            <option key={s} value={s} />
                          ))}
                        </datalist>
                      </>
                    )}
                  </Field>
                )}
              </div>
              <div className="grid gap-4 sm:grid-cols-2">
                <Field label="Unit" error={submitted ? errors.unit : null}>
                  {(c) => (
                    <Input
                      {...c}
                      value={uom}
                      maxLength={31}
                      autoCapitalize="characters"
                      onChange={(e) => setUom(e.target.value)}
                    />
                  )}
                </Field>
                <Field label="Currency">
                  {(c) => (
                    <Select
                      id={c.id}
                      value={priceCurrency}
                      onValueChange={setPriceCurrency}
                      options={currencyCodes.map((code) => ({ value: code, label: code }))}
                    />
                  )}
                </Field>
              </div>
              {india.visible && item ? (
                <ClassificationHistory itemId={item.catalog_item_id} />
              ) : null}
            </Disclosure>
            {canTrack ? (
              <div className="flex flex-col gap-4 border-t border-border pt-4">
                <label className="flex items-center gap-2 text-sm font-medium text-text">
                  <input
                    type="checkbox"
                    data-slot="checkbox"
                    className="size-4"
                    checked={trackStock}
                    disabled={busy || linkRetry !== null}
                    onChange={(e) => {
                      setTrackStock(e.target.checked);
                      if (e.target.checked) setDetailsOpen(true);
                    }}
                  />
                  Track stock
                </label>
                {tracking ? (
                  <StockTracking
                    bookId={bookId}
                    defaults={defaults.data}
                    loading={book.isPending || (bookId != null && defaults.isPending)}
                    error={defaults.error ? queryError(defaults.error) : null}
                    resolved={accounts}
                    onPick={(field, choice) =>
                      setAccountDraft((draft) => ({ ...draft, [field]: choice }))
                    }
                    showErrors={submitted}
                  />
                ) : null}
              </div>
            ) : null}
            {kind === "GOOD" && !item?.inv_item_id && untrackableCode ? (
              <p className="m-0 border-t border-border pt-4 text-sm text-text-2">
                Lowercase codes can't be tracked in stock.
              </p>
            ) : null}
            {kind === "GOOD" && editing && !tracking ? (
              <Field label="Stock item">
                {(c) => (
                  <EntityPicker
                    id={c.id}
                    aria-describedby={c["aria-describedby"]}
                    value={stock}
                    onChange={setStock}
                    search={searchStock}
                    placeholder="Not tracked in stock"
                    searchPlaceholder="Search matching code"
                    emptyText="No stock items match."
                    clearable
                  />
                )}
              </Field>
            ) : null}
            {linkRetry ? (
              <InlineError
                message={`Stock item created, not linked. ${error ?? ""}`.trim()}
                action={
                  <Button
                    size="compact"
                    disabled={relink.isPending}
                    onClick={() => {
                      setError(null);
                      relink.mutate(linkRetry);
                    }}
                  >
                    {relink.isPending ? "Linking…" : "Link"}
                  </Button>
                }
              />
            ) : error ? (
              <InlineError message={error} />
            ) : null}
          </form>
        </DialogContent>
      ) : null}
    </Dialog>
  );
}
