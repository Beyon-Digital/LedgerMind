//! One reorder suggestion: why it is due, and a draft purchase order the person
//! reviews before it is created. Nothing is sent to the vendor.

import React, { useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useRouter } from "expo-router";
import { formatAmount } from "@finops/api-client";
import { Button, FormField, Kv, NText } from "@finops/ui-native";

import { SearchPicker } from "../../components/search-picker";
import { Sheet } from "../../components/sheet";
import { useBaseCurrency } from "../../lib/base-currency";
import { usePrimaryBook } from "../../lib/finance";
import {
  daysText,
  draftReorder,
  listCatalogItems,
  projectionSentence,
  refusalSentence,
  suiteKeys,
  trimZeros,
  useAttempt,
  useCan,
  type ReorderLine,
} from "../../lib/items";
import { usePartyOptions } from "../../lib/pickers";
import { CommandRefused } from "../../lib/standard";
import { useActiveTenant } from "../../lib/ui-hooks";
import { Field, InlineError } from "../items/parts";

export function ReorderSheet({
  line,
  onClose,
}: {
  line: ReorderLine;
  onClose: () => void;
}): React.JSX.Element {
  const router = useRouter();
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const can = useCan();
  const bookId = usePrimaryBook().data ?? null;
  const base = useBaseCurrency();
  const currency = line.currency ?? base;
  const [vendor, setVendor] = useState(line.preferred_vendor_party_id ?? "");
  const [quantity, setQuantity] = useState(
    line.suggested_qty ? trimZeros(line.suggested_qty) : "1",
  );
  const [price, setPrice] = useState(
    line.last_price ? trimZeros(line.last_price) : "",
  );
  const [submitted, setSubmitted] = useState(false);
  const attempt = useAttempt("reorder");
  const vendors = usePartyOptions("VENDOR");
  if (vendor && !vendors.some((o) => o.value === vendor)) {
    vendors.unshift({ value: vendor, label: line.vendor_name ?? "Vendor" });
  }
  const errors = {
    vendor: vendor ? null : "Choose a vendor.",
    quantity:
      /^\d{1,20}(\.\d{1,8})?$/.test(quantity.trim()) && /[1-9]/.test(quantity)
        ? null
        : "Enter a quantity above zero.",
    price: /^\d{1,20}(\.\d{1,4})?$/.test(price.trim())
      ? null
      : "Enter a price such as 12 or 12.50.",
  };

  const draft = useMutation({
    meta: { success: "Draft order created" },
    mutationFn: async () => {
      const page = await listCatalogItems({
        q: line.sku,
        status: "ACTIVE",
        limit: 25,
      });
      const catalog = page.items.find((i) => i.inv_item_id === line.item_id);
      if (!catalog) {
        throw new CommandRefused(
          `${line.item_name} is not in your item list as an active stock item, so it cannot go on an order. Add it under Items and track its stock.`,
        );
      }
      return draftReorder(
        {
          book_id: bookId as string,
          party_id: vendor,
          currency: currency as string,
          catalog_item_id: catalog.catalog_item_id,
          description: line.item_name,
          uom: line.uom,
          quantity: quantity.trim(),
          unit_price: price.trim(),
        },
        attempt.key(),
      );
    },
    onSuccess: async (poId) => {
      attempt.settle();
      await client.invalidateQueries({ queryKey: suiteKeys(tenant).root });
      onClose();
      router.push(`/purchases/orders/${poId}` as never);
    },
    onError: (reason) => attempt.settle(reason),
  });
  const show = (problem: string | null) => (submitted ? problem : null);

  return (
    <Sheet open title={line.item_name} onClose={onClose}>
      <NText variant="small" color="secondary">
        {projectionSentence(line)}
      </NText>
      <Kv label="Warehouse" value={line.warehouse_name} />
      <Kv label="Lead time" value={daysText(String(line.lead_time_days))} />
      <Kv
        label="Approved price"
        value={
          line.last_price
            ? formatAmount(line.last_price, line.currency)
            : "No approved price"
        }
      />
      {can("procurement.po.create") ? (
        <>
          <FormField label="Vendor">
            <SearchPicker
              label="Vendor"
              value={vendor}
              placeholder="No preferred vendor"
              options={vendors}
              onChange={setVendor}
            />
            <InlineError message={show(errors.vendor)} />
          </FormField>
          <Field
            label={`Quantity (${line.uom})`}
            value={quantity}
            onChangeText={setQuantity}
            keyboardType="decimal-pad"
            error={show(errors.quantity)}
          />
          <Field
            label={`Unit price (${currency ?? ""})`}
            value={price}
            onChangeText={setPrice}
            keyboardType="decimal-pad"
            error={show(errors.price)}
          />
          <InlineError
            message={
              draft.error
                ? refusalSentence(draft.error, "The order was not created.")
                : null
            }
          />
          <Button
            loading={draft.isPending}
            disabled={draft.isPending || !bookId || !currency}
            onPress={() => {
              setSubmitted(true);
              draft.reset();
              if (!errors.vendor && !errors.quantity && !errors.price)
                draft.mutate();
            }}
          >
            Draft purchase order
          </Button>
        </>
      ) : null}
    </Sheet>
  );
}
