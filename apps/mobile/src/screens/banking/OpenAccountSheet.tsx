//! Adding a bank account to the books. Only its last four digits are asked for.

import React, { useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { FormField, TextField } from "@finops/ui-native";

import { CommandSheet } from "../../components/command-sheet";
import { SearchPicker } from "../../components/search-picker";
import { useBaseCurrency } from "../../lib/base-currency";
import { CURRENCIES } from "../../lib/purchases";
import { workspaceKeys } from "../../lib/query";
import { placeFor } from "../../lib/bank-place";
import { usePrimaryBook } from "../../lib/finance";
import { openBankAccount } from "../../lib/setup-commands";
import { useActiveTenant } from "../../lib/ui-hooks";
import { useSalesCommand } from "../sales/parts";

export function OpenAccountSheet({
  open,
  onClose,
}: {
  open: boolean;
  onClose: () => void;
}): React.JSX.Element {
  const client = useQueryClient();
  const tenant = useActiveTenant();
  const base = useBaseCurrency();
  const book = usePrimaryBook();
  const [name, setName] = useState("");
  const [bank, setBank] = useState("");
  const [digits, setDigits] = useState("");
  const [picked, setPicked] = useState("");
  const currency = picked || base || "";
  const command = useSalesCommand({
    prefix: "bank-account",
    run: async (key) => {
      if (!book.data)
        throw new Error("Your books are still loading. Try again.");
      return openBankAccount(
        {
          display_name: name,
          institution: bank,
          currency,
          last_digits: digits,
          ledger_account_id: await placeFor({ name, currency }, book.data),
        },
        key,
      );
    },
    fallback: "The account was not added.",
    success: "Bank account added",
    onDone: () => {
      setName("");
      setBank("");
      setDigits("");
      onClose();
      return client.invalidateQueries({
        queryKey: workspaceKeys.tenant(tenant),
      });
    },
  });
  const field = (
    label: string,
    value: string,
    onChangeText: (text: string) => void,
    locked: boolean,
    extra: Partial<React.ComponentProps<typeof TextField>> = {},
  ) => (
    <FormField label={label}>
      <TextField
        accessibilityLabel={label}
        editable={!locked}
        value={value}
        onChangeText={onChangeText}
        {...extra}
      />
    </FormField>
  );
  return (
    <CommandSheet
      open={open}
      title="Open a bank account"
      confirm="Add account"
      command={command}
      ready={name.trim() !== "" && currency !== "" && /^\d{4}$/.test(digits)}
      onClose={onClose}
    >
      {(locked) => (
        <>
          {field("Account name", name, setName, locked)}
          {field("Bank", bank, setBank, locked, { placeholder: "Optional" })}
          {field(
            "Last four digits",
            digits,
            // A whole number pasted here keeps only its last four.
            (text) => setDigits(text.replace(/\D/g, "").slice(-4)),
            locked,
            { inputMode: "numeric" },
          )}
          <SearchPicker
            label="Currency"
            placeholder="Choose a currency"
            value={currency}
            options={CURRENCIES.map((code) => ({
              value: String(code),
              label: String(code),
            }))}
            onChange={setPicked}
          />
        </>
      )}
    </CommandSheet>
  );
}
