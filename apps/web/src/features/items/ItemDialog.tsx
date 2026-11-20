//! Create or edit one catalog item: name, kind, unit, HSN or SAC, tax category,
//! a default price and, for goods, the stock item it is tracked as. The SKU is
//! the item's key, so it cannot change after the item exists.

import { useRef, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Button,
  Dialog,
  DialogClose,
  DialogContent,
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
import {
  hsnSacError,
  skuError,
  taxCategoryError,
  taxCategorySuggestions,
  trimPrice,
} from "./itemModel";

const reasons: ReadonlyArray<[string, string]> = [
  ["invalid_hsn_sac", "Use 4, 6 or 8 digits for the HSN or SAC code."],
  ["invalid_tax_category", "Use a lowercase category such as goods or exempt."],
  ["stock_sku_mismatch", "The stock item's code must be the same as this item's code."],
  ["stock_already_linked", "That stock item is already linked to another item."],
  ["service_cannot_have_stock", "A service cannot be tracked in stock."],
  ["version_conflict", "Someone changed this item. Reload it and try again."],
];
const sentence = (reason: unknown) => {
  const text = reason instanceof Error ? reason.message : "";
  return (
    reasons.find(([key]) => text.includes(key))?.[1] ?? (text || "The item could not be saved.")
  );
};

interface StockChoice extends PickerItem {
  sku: string;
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
  const [priceCurrency, setPriceCurrency] = useState(firstPrice?.currency ?? "INR");
  const [price, setPrice] = useState(firstPrice ? trimPrice(firstPrice.unit_price) : "");
  const [stock, setStock] = useState<StockChoice | null>(
    item?.inv_item_id
      ? { id: item.inv_item_id, label: item.stock_name ?? "Stock item", sku: item.sku }
      : null,
  );
  const [submitted, setSubmitted] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const key = useRef(newAttemptKey("catalog"));

  const errors = {
    sku: skuError(sku),
    label: label.trim() ? null : "Enter a name.",
    hsn: hsnSacError(hsn),
    category: taxCategoryError(category),
    price:
      price.trim() && !/^\d{1,20}(\.\d{1,8})?$/.test(price.trim())
        ? "Enter an amount such as 1500 or 1500.50."
        : null,
  };
  const invalid = Object.values(errors).some(Boolean);

  const save = useMutation({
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
    onError: (reason) => setError(sentence(reason)),
  });

  const searchStock = async (q: string, signal: AbortSignal): Promise<StockChoice[]> => {
    const page = await listStockItems({ q: q || undefined, limit: 25 }, { signal });
    return page.items.map((s) => ({ id: s.item_id, label: s.name, detail: s.sku, sku: s.sku }));
  };

  return (
    <Dialog open={open} onOpenChange={(next) => (save.isPending ? undefined : onOpenChange(next))}>
      {open ? (
        <DialogContent
          title={editing ? "Edit item" : "New item"}
          description="The tax code and category help work out tax on invoices and bills."
          footer={
            <>
              {item ? (
                <Button variant="ghost" disabled={save.isPending} onClick={askCopilot}>
                  Ask Copilot
                </Button>
              ) : null}
              <DialogClose asChild>
                <Button variant="secondary" disabled={save.isPending}>
                  Cancel
                </Button>
              </DialogClose>
              <Button variant="primary" type="submit" form="item-form" disabled={save.isPending}>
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
              if (!invalid) save.mutate();
            }}
          >
            <div className="grid gap-4 sm:grid-cols-2">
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
              <Field label="Kind">
                {(c) => (
                  <Select
                    id={c.id}
                    value={kind}
                    onValueChange={(v) => setKind(v as "GOOD" | "SERVICE")}
                    options={[
                      { value: "GOOD", label: "Goods" },
                      { value: "SERVICE", label: "Service" },
                    ]}
                  />
                )}
              </Field>
            </div>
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
              <Field
                label={kind === "SERVICE" ? "SAC code" : "HSN code"}
                help="4, 6 or 8 digits."
                error={submitted ? errors.hsn : null}
              >
                {(c) => (
                  <Input
                    {...c}
                    inputMode="numeric"
                    className="tabular-nums"
                    value={hsn}
                    maxLength={8}
                    onChange={(e) => setHsn(e.target.value)}
                  />
                )}
              </Field>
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
            </div>
            <div className="grid gap-4 sm:grid-cols-3">
              <Field label="Unit" help="For example EA or KG.">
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
                    options={CURRENCIES.map((code) => ({ value: code, label: code }))}
                  />
                )}
              </Field>
              <Field label="Default price" error={submitted ? errors.price : null}>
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
            </div>
            {kind === "GOOD" && editing ? (
              <Field label="Stock item" help="Optional. Its code must match this item's code.">
                {(c) => (
                  <EntityPicker
                    id={c.id}
                    aria-describedby={c["aria-describedby"]}
                    value={stock}
                    onChange={setStock}
                    search={searchStock}
                    placeholder="Not tracked in stock"
                    searchPlaceholder="Search stock items"
                    emptyText="No stock items match."
                    clearable
                  />
                )}
              </Field>
            ) : null}
            {error ? <InlineError message={error} /> : null}
          </form>
        </DialogContent>
      ) : null}
    </Dialog>
  );
}
