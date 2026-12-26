//! Who an expense claim is for, with a way to add someone who is not listed.

import React, { useState } from "react";
import { View } from "react-native";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { FormField, IconButton, Notice, TextField } from "@finops/ui-native";

import type { PartyRow } from "../lib/contacts";
import { createEmployee, employeeKey, listEmployees } from "../lib/employees";
import { useCan } from "../lib/items";
import { stale } from "../lib/query";
import { queryError, useActiveTenant } from "../lib/ui-hooks";
import { useSalesCommand } from "../screens/sales/parts";
import { CommandSheet } from "./command-sheet";
import { SearchPicker } from "./search-picker";

function AddEmployee({
  open,
  onClose,
  onAdded,
}: {
  open: boolean;
  onClose: () => void;
  onAdded: (partyId: string) => void;
}): React.JSX.Element {
  const client = useQueryClient();
  const tenant = useActiveTenant();
  const [name, setName] = useState("");
  const [email, setEmail] = useState("");
  const command = useSalesCommand({
    prefix: "employee",
    run: (key) =>
      createEmployee({ name: name.trim(), email: email.trim() || null }, key),
    fallback: "The employee was not added.",
    success: "Employee added",
    onDone: (partyId) => {
      // Shown at once; the list is read again behind it.
      if (partyId)
        client.setQueryData<PartyRow[]>(employeeKey(tenant), (people = []) => [
          ...people,
          {
            party_id: partyId,
            display_name: name.trim(),
            status: "ACTIVE",
            roles: ["PAYEE"],
            email: email.trim() || null,
          },
        ]);
      onAdded(partyId);
      setName("");
      setEmail("");
      onClose();
      void client.invalidateQueries({ queryKey: employeeKey(tenant) });
    },
  });
  return (
    <CommandSheet
      open={open}
      title="Add an employee"
      confirm="Add"
      command={command}
      ready={name.trim() !== ""}
      onClose={onClose}
    >
      {(locked) => (
        <>
          <FormField label="Name">
            <TextField
              accessibilityLabel="Employee name"
              autoCapitalize="words"
              editable={!locked}
              value={name}
              onChangeText={setName}
            />
          </FormField>
          <FormField label="Email">
            <TextField
              accessibilityLabel="Employee email"
              placeholder="Optional"
              autoCapitalize="none"
              autoCorrect={false}
              inputMode="email"
              editable={!locked}
              value={email}
              onChangeText={setEmail}
            />
          </FormField>
        </>
      )}
    </CommandSheet>
  );
}

export function EmployeePicker({
  value,
  onChange,
}: {
  value: string;
  onChange: (partyId: string) => void;
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const can = useCan();
  const [adding, setAdding] = useState(false);
  const people = useQuery({
    queryKey: employeeKey(tenant),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listEmployees({ signal }),
  });
  return (
    <>
      <View style={{ flexDirection: "row", alignItems: "center", gap: 8 }}>
        <View style={{ flex: 1, minWidth: 0 }}>
          <SearchPicker
            label="Claimant"
            placeholder="Choose an employee"
            value={value}
            options={(people.data ?? []).map((person) => ({
              value: person.party_id,
              label: person.display_name,
              subtitle: person.email ?? undefined,
            }))}
            onChange={onChange}
          />
        </View>
        {can("commercial.party.create") ? (
          <IconButton
            icon="plus"
            size={44}
            accessibilityLabel="Add an employee"
            onPress={() => setAdding(true)}
          />
        ) : null}
      </View>
      {people.error ? (
        <Notice tone="danger">{queryError(people.error)}</Notice>
      ) : null}
      <AddEmployee
        open={adding}
        onClose={() => setAdding(false)}
        onAdded={onChange}
      />
    </>
  );
}
