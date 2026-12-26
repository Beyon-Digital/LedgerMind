//! One line of a claim: what was spent, its receipt, and what becomes of its
//! GST. The supplier's invoice is filled from the receipt, for the person to
//! check.

import React, { useEffect } from "react";
import { scaledMoney } from "@finops/api-client";
import {
  Button,
  CardShell,
  FormField,
  Segmented,
  TextField,
} from "@finops/ui-native";

import { DateField } from "../../components/date-field";
import { PurchaseTax } from "../../components/purchase-tax";
import type { PickedDocument } from "../../lib/documents";
import {
  NOTHING_SAID,
  NO_SUPPLIER,
  creditShown,
  useCreditPreview,
  type Bought,
  type Supplier,
} from "../../lib/purchase-facts";
import { expenseCategoryIcon } from "../../lib/row-icons";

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

export function ClaimLineCard({
  line,
  title,
  currency,
  claimantId,
  reportDate,
  disabled,
  onChange,
  onReceipt,
  onRemove,
  onShown,
}: {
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
  onRemove?: () => void;
  /** Whether what becomes of its GST has been shown, so it may be sent. */
  onShown: (id: number, shown: boolean) => void;
}): React.JSX.Element {
  const amount = lineAmount(line);
  const credit = useCreditPreview(
    amount ? { kind: "claim", date: reportDate, currency, amount } : null,
    line.bought,
    claimantId,
  );
  const shown = creditShown(line.bought, claimantId, credit, reportDate);
  useEffect(() => onShown(line.id, shown), [onShown, line.id, shown]);
  return (
    <CardShell icon="receipt" title={title}>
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
            label: category.charAt(0) + category.slice(1).toLowerCase(),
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
      {onRemove ? (
        <Button
          variant="ghost"
          size="sm"
          disabled={disabled}
          onPress={onRemove}
        >
          Remove line
        </Button>
      ) : null}
    </CardShell>
  );
}
