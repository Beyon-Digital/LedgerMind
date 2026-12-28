//! The fields the GST wizards share. Codes are chosen by name, amounts stay the
//! exact text that was typed.

import React, { useState } from "react";
import { StyleSheet, View } from "react-native";
import { FormField, Segmented, TextField } from "@finops/ui-native";
import { GST_STATES } from "@finops/api-client";

import { SearchPicker } from "../../components/search-picker";

export function AmountField({
  label,
  value,
  onChange,
  hint,
}: {
  label: string;
  value: string | undefined;
  onChange: (value: string) => void;
  hint?: string;
}): React.JSX.Element {
  return (
    <FormField label={label} hint={hint}>
      <TextField
        accessibilityLabel={label}
        keyboardType="decimal-pad"
        value={value ?? ""}
        onChangeText={onChange}
      />
    </FormField>
  );
}

const states = GST_STATES.map(({ code, name }) => ({
  value: code,
  label: name,
  subtitle: code,
}));

export function StatePicker({
  label,
  value,
  onChange,
}: {
  label: string;
  value: string | undefined;
  onChange: (code: string) => void;
}): React.JSX.Element {
  // A code from an imported file is kept and shown, even one not on the list.
  const known = !value || states.some((state) => state.value === value);
  return (
    <FormField label={label}>
      <SearchPicker
        label={label}
        placeholder="Choose a state"
        value={value ?? ""}
        options={known ? states : [...states, { value, label: value }]}
        onChange={onChange}
        clearLabel="No state"
      />
    </FormField>
  );
}

interface Split {
  cgst: string;
  sgst: string;
  igst: string;
  cess: string;
}

/** The tax on a document: CGST and SGST within a state, IGST between states.
 * The other kind is emptied when it is switched, since a document has one or
 * the other; one that arrived with both shows both, to be put right. */
export function TaxSplit({
  value,
  onChange,
}: {
  value: Split;
  onChange: (patch: Partial<Split>) => void;
}): React.JSX.Element {
  const within = Boolean(value.cgst || value.sgst);
  const between = Boolean(value.igst);
  const [chosen, setChosen] = useState<"within" | "between">(
    between && !within ? "between" : "within",
  );
  const both = within && between;
  return (
    <View>
      <Segmented
        value={chosen}
        onChange={(next) => {
          setChosen(next);
          onChange(next === "within" ? { igst: "" } : { cgst: "", sgst: "" });
        }}
        options={[
          { value: "within", label: "Same state" },
          { value: "between", label: "Another state" },
        ]}
        style={styles.split}
      />
      {both || chosen === "within" ? (
        <View style={styles.pair}>
          <View style={styles.half}>
            <AmountField
              label="CGST"
              value={value.cgst}
              onChange={(cgst) => onChange({ cgst })}
            />
          </View>
          <View style={styles.half}>
            <AmountField
              label="SGST"
              value={value.sgst}
              onChange={(sgst) => onChange({ sgst })}
            />
          </View>
        </View>
      ) : null}
      {both || chosen === "between" ? (
        <AmountField
          label="IGST"
          value={value.igst}
          onChange={(igst) => onChange({ igst })}
        />
      ) : null}
      <AmountField
        label="Cess"
        hint="Optional"
        value={value.cess}
        onChange={(cess) => onChange({ cess })}
      />
    </View>
  );
}

const styles = StyleSheet.create({
  split: { marginBottom: 18 },
  pair: { flexDirection: "row", gap: 12 },
  half: { flex: 1 },
});
