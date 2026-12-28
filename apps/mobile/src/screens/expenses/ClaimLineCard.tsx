//! One line of a claim: a row in the claim's list, and the sheet that asks what
//! was spent, its receipt, and what becomes of its GST. The supplier's invoice
//! is filled from the receipt, for the person to check.

import React, { useEffect } from "react";
import { View } from "react-native";
import { formatAmount, scaledMoney } from "@finops/api-client";
import {
  Button,
  FormField,
  ListRow,
  Segmented,
  TextField,
} from "@finops/ui-native";

import { DateField } from "../../components/date-field";
import { PurchaseTax } from "../../components/purchase-tax";
import { Sheet } from "../../components/sheet";
import type { PickedDocument } from "../../lib/documents";
import {
  NOTHING_SAID,
  NO_SUPPLIER,
  creditOutcome,
  creditShown,
  useCreditPreview,
  type Bought,
  type Supplier,
} from "../../lib/purchase-facts";
import { expenseCategoryIcon } from "../../lib/row-icons";
import { useTaxName } from "../../lib/standard-hooks";
import { shortDate } from "../../lib/ui-hooks";

const CATEGORIES = ["TRAVEL", "MEALS", "SUPPLIES", "SOFTWARE", "OTHER"];
const AMOUNT = /^\d{1,24}(\.\d{1,4})?$/;

export interface ClaimLine {
  id: number;
  description: string;
  expense_date: string;
  category: string;
  paid_by: "PERSONAL" | "COMPANY_CARD";
  amount: string;
  bought: Bought;
  receipt: PickedDocument | null;
  reading: boolean;
  /** What the receipt said about its supplier. */
  read: Partial<Supplier>;
}

export const newLine = (
  id: number,
  day: string,
  category = "OTHER",
): ClaimLine => ({
  id,
  description: "",
  expense_date: day,
  category,
  paid_by: "PERSONAL",
  amount: "",
  bought: { ...NOTHING_SAID, supplier: NO_SUPPLIER },
  receipt: null,
  reading: false,
  read: {},
});

export const lineAmount = (line: ClaimLine): string | null => {
  const amount = line.amount.trim();
  return AMOUNT.test(amount) && scaledMoney(amount) > 0n ? amount : null;
};

const categoryWords = (category: string): string =>
  category.charAt(0) + category.slice(1).toLowerCase();

/** What becomes of a line's GST. */
export interface LineCredit {
  /** It has been worked out as it will be sent, so the line may be. */
  shown: boolean;
  /** It is being worked out. */
  pending: boolean;
  /** "₹180.00 GST claimed", or nothing when there is none. */
  words: string | null;
}

/** What a line still needs, in words, or nothing. */
export const lineLacks = (
  line: ClaimLine,
  credit: LineCredit | undefined,
  taxName: string,
): string | null =>
  [
    line.description.trim() ? null : "description",
    lineAmount(line) ? null : "amount",
    lineAmount(line) &&
    line.bought.taxCode &&
    !credit?.shown &&
    !credit?.pending
      ? `${taxName} details`
      : null,
  ]
    .filter(Boolean)
    .join(" and ") || null;

export function ClaimLineRow({
  line,
  title,
  currency,
  credit,
  lacks,
  onPress,
}: {
  line: ClaimLine;
  title: string;
  currency: string;
  credit: LineCredit | undefined;
  lacks: string | null;
  onPress: () => void;
}): React.JSX.Element {
  const amount = lineAmount(line);
  return (
    <ListRow
      icon={expenseCategoryIcon(line.category)}
      title={line.description.trim() || categoryWords(line.category)}
      subtitle={[
        title,
        shortDate(line.expense_date),
        line.paid_by === "PERSONAL" ? null : "Company card",
        line.reading
          ? "Reading the receipt"
          : line.receipt
            ? "Receipt added"
            : null,
        lacks ? `Still needed: ${lacks}` : credit?.words,
      ]
        .filter(Boolean)
        .join(" · ")}
      amount={amount ? formatAmount(amount, currency) : undefined}
      onPress={onPress}
    />
  );
}

/** The sheet of one line. It stays mounted while it is closed: the claimant and
 * the day of the claim change what becomes of its GST too. */
export function ClaimLineSheet({
  open,
  line,
  title,
  currency,
  claimantId,
  reportDate,
  disabled,
  onChange,
  onReceipt,
  onRemove,
  onClose,
  onCredit,
  children,
}: {
  open: boolean;
  line: ClaimLine;
  title: string;
  currency: string;
  /** Who is owed the money. */
  claimantId: string;
  /** The day the claim is handed in. */
  reportDate: string;
  disabled: boolean;
  onChange: (patch: Partial<ClaimLine>) => void;
  onReceipt: () => void;
  onRemove: () => void;
  onClose: () => void;
  onCredit: (id: number, credit: LineCredit) => void;
  /** A sheet that opens over this one. */
  children?: React.ReactNode;
}): React.JSX.Element {
  const taxName = useTaxName();
  const amount = lineAmount(line);
  const credit = useCreditPreview(
    amount ? { kind: "claim", date: reportDate, currency, amount } : null,
    line.bought,
    claimantId,
  );
  const shown = creditShown(line.bought, claimantId, credit, reportDate);
  const outcome = credit.data
    ? creditOutcome(credit.data, line.bought, taxName)
    : null;
  const { pending } = credit;
  const some = (tax: string | null | undefined): tax is string =>
    !!tax && scaledMoney(tax) !== 0n;
  const words = pending
    ? `Working out the ${taxName}`
    : [
        some(outcome?.claimed) &&
          `${formatAmount(outcome.claimed, currency)} ${taxName} claimed`,
        some(outcome?.toCost) &&
          `${formatAmount(outcome.toCost, currency)} ${taxName} added to the cost`,
      ]
        .filter(Boolean)
        .join(", ") || null;
  useEffect(
    () => onCredit(line.id, { shown, pending, words }),
    [onCredit, line.id, shown, pending, words],
  );
  return (
    <Sheet
      open={open}
      title={title}
      onClose={onClose}
      footer={
        <>
          <Button variant="ghost" disabled={disabled} onPress={onRemove}>
            Remove
          </Button>
          <View style={{ flex: 1 }}>
            <Button block onPress={onClose}>
              Done
            </Button>
          </View>
        </>
      }
    >
      <Button
        variant="secondary"
        icon="upload"
        block
        loading={line.reading}
        disabled={disabled || line.reading}
        onPress={onReceipt}
        style={{ marginBottom: 14 }}
      >
        {line.receipt ? `Receipt: ${line.receipt.name}` : "Add the receipt"}
      </Button>
      <FormField label={`Amount, tax included (${currency})`}>
        <TextField
          accessibilityLabel={`Amount, tax included, ${title}`}
          value={line.amount}
          placeholder="0.00"
          keyboardType="decimal-pad"
          editable={!disabled}
          invalid={line.amount.trim() !== "" && amount === null}
          onChangeText={(text) => onChange({ amount: text })}
        />
      </FormField>
      <FormField label="Description">
        <TextField
          accessibilityLabel={`Description, ${title}`}
          value={line.description}
          placeholder="Taxi to client site"
          editable={!disabled}
          onChangeText={(description) => onChange({ description })}
        />
      </FormField>
      <FormField label="Date">
        <DateField
          label={`Date, ${title}`}
          value={line.expense_date}
          disabled={disabled}
          onChange={(expense_date) => onChange({ expense_date })}
        />
      </FormField>
      <FormField label="Category">
        <Segmented
          options={CATEGORIES.map((category) => ({
            value: category,
            label: categoryWords(category),
            icon: expenseCategoryIcon(category),
          }))}
          value={line.category}
          onChange={(category) => onChange({ category })}
        />
      </FormField>
      <FormField label="Paid by">
        <Segmented
          options={[
            { value: "PERSONAL", label: "Personal", icon: "wallet" },
            { value: "COMPANY_CARD", label: "Company card", icon: "payments" },
          ]}
          value={line.paid_by}
          onChange={(paid_by) =>
            onChange({ paid_by: paid_by as ClaimLine["paid_by"] })
          }
        />
      </FormField>
      <PurchaseTax
        value={line.bought}
        onChange={(bought) => onChange({ bought })}
        hasVendor={claimantId !== ""}
        needs="Choose the claimant"
        by={reportDate}
        fromReceipt={line.read}
        preview={credit}
        disabled={disabled}
      />
      {children}
    </Sheet>
  );
}
