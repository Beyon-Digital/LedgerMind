//! The tax in a purchase that is already paid: its code, what was bought, and
//! what will be claimed and what goes to cost before anything is saved. A
//! person may answer for themselves, with a reason.

import React from "react";
import { View } from "react-native";
import { useQuery } from "@tanstack/react-query";
import {
  STATED_REASON_MIN,
  formatAmount,
  statedReasonError,
} from "@finops/api-client";
import {
  Button,
  Card,
  FormField,
  Kv,
  NIcon,
  NText,
  Notice,
  RowSkeleton,
  useTheme,
} from "@finops/ui-native";

import { hsnSacError, listActiveItems, suiteKeys } from "../lib/items";
import {
  NOTHING_SAID,
  creditOutcome,
  purchaseRefusal,
  supplierErrors,
  useTaxCodes,
  type Bought,
  type CreditOutcome,
  type CreditPreview,
  type Supplier,
} from "../lib/purchase-facts";
import { stale } from "../lib/query";
import { useTaxName } from "../lib/standard-hooks";
import { queryError, useActiveTenant } from "../lib/ui-hooks";
import { Field, InlineError } from "../screens/items/parts";
import { REASON_MAX } from "./command-sheet";
import { DateField } from "./date-field";
import { SearchPicker } from "./search-picker";

export function PurchaseTax({
  value,
  onChange,
  hasVendor,
  needs = "Choose a vendor",
  by = "",
  fromReceipt = NOTHING_READ,
  preview,
  disabled = false,
}: {
  value: Bought;
  onChange: (next: Bought) => void;
  /** A tax code needs somebody who charged it. */
  hasVendor: boolean;
  /** Who is missing, when nobody is chosen. */
  needs?: string;
  /** The day a claim is handed in, when this is a line of one. */
  by?: string;
  /** What the receipt said, for the person to check. */
  fromReceipt?: Partial<Supplier>;
  preview: CreditPreview;
  disabled?: boolean;
}): React.JSX.Element | null {
  const tenant = useActiveTenant();
  const taxName = useTaxName();
  const codes = useTaxCodes();
  const taxed = value.taxCode !== "";
  const items = useQuery({
    queryKey: suiteKeys(tenant).activeItems(),
    staleTime: stale.accounts,
    enabled: taxed,
    queryFn: ({ signal }) => listActiveItems({ signal }),
  });
  if (codes.length === 0 && !taxed) return null;
  // An answer was about what was said before.
  const say = (part: Partial<Bought>) =>
    onChange({ ...value, ...part, answer: null });
  return (
    <>
      <FormField label={taxName} hint={taxed && !hasVendor ? needs : undefined}>
        <SearchPicker
          label={taxName}
          placeholder={`No ${taxName}`}
          clearLabel={`No ${taxName}`}
          value={value.taxCode}
          options={codes}
          disabled={disabled}
          onChange={(taxCode) =>
            taxCode
              ? say({ taxCode })
              : onChange({ ...NOTHING_SAID, supplier: value.supplier })
          }
        />
      </FormField>
      {taxed && (items.data?.length || value.itemId) ? (
        <FormField label="What was bought">
          <SearchPicker
            label="What was bought"
            placeholder="Choose an item"
            clearLabel="No item"
            value={value.itemId}
            options={(items.data ?? []).map((item) => ({
              value: item.catalog_item_id,
              label: item.label,
              subtitle: item.hsn_sac ?? item.sku,
            }))}
            disabled={disabled}
            onChange={(itemId) => say({ itemId, code: "" })}
          />
        </FormField>
      ) : null}
      {taxed && !value.itemId && taxName === "GST" ? (
        <Field
          label="HSN or SAC code"
          value={value.code}
          onChangeText={(code) => say({ code })}
          keyboardType="number-pad"
          maxLength={8}
          editable={!disabled}
          error={hsnSacError(value.code) ?? undefined}
        />
      ) : null}
      {taxed && value.supplier && taxName === "GST" ? (
        <SupplierFields
          value={value.supplier}
          onChange={(supplier) => onChange({ ...value, supplier })}
          by={by}
          read={fromReceipt}
          disabled={disabled}
        />
      ) : null}
      {taxed ? (
        <Credit
          value={value}
          onChange={onChange}
          preview={preview}
          taxName={taxName}
          disabled={disabled}
        />
      ) : null}
    </>
  );
}

const NOTHING_READ: Partial<Supplier> = {};

/** The supplier's own invoice, which a claim's GST is claimed on. What the
 * receipt said is marked until the person changes it. */
function SupplierFields({
  value,
  onChange,
  by,
  read,
  disabled,
}: {
  value: Supplier;
  onChange: (next: Supplier) => void;
  by: string;
  read: Partial<Supplier>;
  disabled: boolean;
}): React.JSX.Element {
  const errors = supplierErrors(value, by);
  const hint = (part: keyof Supplier) =>
    value[part] && value[part] === read[part]
      ? "From the receipt. Check it."
      : undefined;
  return (
    <>
      <Field
        label="Supplier’s GSTIN"
        hint={hint("gstin")}
        value={value.gstin}
        onChangeText={(gstin) => onChange({ ...value, gstin })}
        autoCapitalize="characters"
        autoCorrect={false}
        maxLength={20}
        editable={!disabled}
        error={errors.gstin}
      />
      <Field
        label="Supplier’s invoice number"
        hint={hint("number")}
        value={value.number}
        onChangeText={(number) => onChange({ ...value, number })}
        autoCorrect={false}
        maxLength={100}
        editable={!disabled}
        error={errors.number}
      />
      <FormField label="Supplier’s invoice date" hint={hint("date")}>
        <DateField
          label="Supplier’s invoice date"
          value={value.date}
          placeholder="Pick a date"
          required={false}
          disabled={disabled}
          onChange={(date) => onChange({ ...value, date })}
        />
        <InlineError message={errors.date} />
      </FormField>
    </>
  );
}

function Credit({
  value,
  onChange,
  preview,
  taxName,
  disabled,
}: {
  value: Bought;
  onChange: (next: Bought) => void;
  preview: CreditPreview;
  taxName: string;
  disabled: boolean;
}): React.JSX.Element | null {
  const words = preview.error ? purchaseRefusal(preview.error) : null;
  const outcome = preview.data
    ? creditOutcome(preview.data, value, taxName)
    : null;
  const answer = value.answer;
  if (!preview.pending && !preview.error && !outcome && !answer) return null;
  const change = outcome?.change;
  return (
    <Card style={{ marginBottom: 14 }}>
      {preview.pending ? (
        <View accessibilityLabel={`Working out the ${taxName}`}>
          <RowSkeleton />
        </View>
      ) : preview.error ? (
        <Notice
          tone="danger"
          action={
            words ? undefined : (
              <Button variant="ghost" size="sm" onPress={preview.refetch}>
                Try again
              </Button>
            )
          }
        >
          {words ??
            `Couldn’t work out the ${taxName}. ${queryError(preview.error)}`}
        </Notice>
      ) : outcome ? (
        <CreditFigures outcome={outcome} currency={preview.data!.currency} />
      ) : null}
      {/* Stays while the figures load again, or typing would lose its place. */}
      {answer ? (
        <View style={{ marginTop: 12, gap: 8 }}>
          <Field
            label={
              answer.outcome === "ELIGIBLE"
                ? "Why claim it"
                : "Why not claim it"
            }
            multiline
            maxLength={REASON_MAX}
            editable={!disabled}
            placeholder={`At least ${STATED_REASON_MIN} characters`}
            value={answer.reason}
            onChangeText={(reason) =>
              onChange({ ...value, answer: { ...answer, reason } })
            }
            error={
              answer.reason.trim() ? statedReasonError(answer.reason) : null
            }
          />
          <Button
            size="sm"
            variant="secondary"
            disabled={disabled}
            onPress={() => onChange({ ...value, answer: null })}
          >
            Undo
          </Button>
        </View>
      ) : change ? (
        <View style={{ marginTop: 12, alignItems: "flex-start" }}>
          <Button
            size="sm"
            variant="secondary"
            disabled={disabled}
            onPress={() =>
              onChange({
                ...value,
                answer: {
                  outcome: change === "claim" ? "ELIGIBLE" : "INELIGIBLE",
                  reason: "",
                },
              })
            }
          >
            {change === "claim" ? "Claim it" : "Don’t claim it"}
          </Button>
        </View>
      ) : null}
    </Card>
  );
}

/** What becomes of the tax, and why. */
export function CreditFigures({
  outcome,
  currency,
}: {
  outcome: CreditOutcome;
  currency: string;
}): React.JSX.Element {
  const { colors } = useTheme();
  const money = (amount: string) => formatAmount(amount, currency);
  const tone = outcome.undecided ? colors.warningDefault : colors.textSecondary;
  return (
    <>
      <Kv label={outcome.tax.label} value={money(outcome.tax.amount)} />
      {outcome.claimed !== null ? (
        <Kv label="Claimed" value={money(outcome.claimed)} />
      ) : null}
      {outcome.toCost !== null ? (
        <Kv label="Added to the cost" value={money(outcome.toCost)} />
      ) : null}
      {outcome.cost !== null ? (
        <Kv label="Total cost" value={money(outcome.cost)} />
      ) : null}
      <View
        accessibilityLiveRegion="polite"
        style={{ flexDirection: "row", gap: 8, marginTop: 4 }}
      >
        <NIcon
          name={outcome.undecided ? "warning" : "check"}
          size={16}
          color={tone}
        />
        <NText variant="small" color={tone} style={{ flex: 1 }}>
          {outcome.why}
        </NText>
      </View>
    </>
  );
}
