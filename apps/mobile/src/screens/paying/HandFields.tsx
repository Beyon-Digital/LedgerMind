//! How a person pays a vendor themselves: cash, cheque, bank transfer, UPI or
//! other, and their own reference. A cheque needs its number; any other
//! reference can wait until the payment is recorded.

import React from "react";
import { PAID_BY, type PaidBy } from "@finops/api-client";
import { FormField, Segmented, TextField } from "@finops/ui-native";

import {
  MAX_REFERENCE,
  PAID_BY_WORDS,
  referenceLabel,
} from "../../lib/payment-words";

export interface Hand {
  paidBy: PaidBy | null;
  /** Kept apart: a cheque's number is no other payment's reference. */
  cheque: string;
  reference: string;
}

export const NO_HAND: Hand = { paidBy: null, cheque: "", reference: "" };

export const handReference = (hand: Hand): string | null =>
  (hand.paidBy === "CHEQUE" ? hand.cheque : hand.reference).trim() || null;

/** What a payment made by hand still lacks, in words, or nothing. */
export function handLacks(hand: Hand): string | null {
  if (hand.paidBy === null) return "how it’s paid";
  return hand.paidBy === "CHEQUE" && !handReference(hand)
    ? "cheque number"
    : null;
}

export function ReferenceField({
  paidBy,
  value,
  onChange,
}: {
  paidBy: string | null | undefined;
  value: string;
  onChange: (value: string) => void;
}): React.JSX.Element {
  const label = referenceLabel(paidBy);
  return (
    <FormField label={label}>
      <TextField
        accessibilityLabel={label}
        placeholder={paidBy === "CHEQUE" ? undefined : "Optional"}
        keyboardType={
          paidBy === "CHEQUE" || paidBy === "UPI"
            ? "numbers-and-punctuation"
            : "default"
        }
        autoCapitalize="characters"
        autoCorrect={false}
        maxLength={MAX_REFERENCE}
        value={value}
        onChangeText={onChange}
      />
    </FormField>
  );
}

export function HandFields({
  value,
  onChange,
}: {
  value: Hand;
  onChange: (value: Hand) => void;
}): React.JSX.Element {
  const { paidBy } = value;
  const field = paidBy === "CHEQUE" ? "cheque" : "reference";
  return (
    <>
      <FormField label="Paid by">
        <Segmented<PaidBy | "">
          options={PAID_BY.map((each) => ({
            value: each,
            label: PAID_BY_WORDS[each].label,
            icon: PAID_BY_WORDS[each].icon,
          }))}
          value={paidBy ?? ""}
          onChange={(next) => {
            if (next) onChange({ ...value, paidBy: next });
          }}
        />
      </FormField>
      {paidBy ? (
        <ReferenceField
          key={field}
          paidBy={paidBy}
          value={value[field]}
          onChange={(text) => onChange({ ...value, [field]: text })}
        />
      ) : null}
    </>
  );
}
