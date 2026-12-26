//! Tax registrations: which rule packs are on in this workspace, turning one on
//! or off, and moving one to its newer version.

import React, { useState } from "react";
import { View } from "react-native";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { taxV2Api, type TaxRegistration } from "@finops/api-client";
import {
  Button,
  DataCard,
  FormField,
  ListRow,
  Notice,
  TextField,
} from "@finops/ui-native";

import { CommandSheet } from "../../components/command-sheet";
import { SearchPicker } from "../../components/search-picker";
import { getPreferences } from "../../lib/preferences";
import { invalidateTaxWrites, stale, workspaceKeys } from "../../lib/query";
import {
  changeRegistration,
  enableOptions,
  type TaxChange,
} from "../../lib/setup-commands";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import { confirmFirst, useSalesCommand } from "../sales/parts";

const nameOf = (r: TaxRegistration) =>
  `${r.display_name ?? r.pack_id} · ${r.jurisdiction}`;

export function RegistrationsCard(): React.JSX.Element {
  const client = useQueryClient();
  const tenant = useActiveTenant();
  const registrations = useQuery({
    queryKey: workspaceKeys.taxRegistrations(tenant),
    staleTime: stale.tax,
    queryFn: ({ signal }) =>
      taxV2Api.registrations({ include_inactive: true }, { signal }),
  });
  const packs = useQuery({
    queryKey: workspaceKeys.taxPacks(tenant),
    staleTime: stale.taxPacks,
    queryFn: ({ signal }) => taxV2Api.packs({ signal }),
  });
  const preferences = useQuery({
    queryKey: workspaceKeys.preferences(tenant),
    staleTime: stale.tenants,
    queryFn: ({ signal }) => getPreferences({ signal }),
  });
  const [enabling, setEnabling] = useState(false);
  const [picked, setPicked] = useState("");
  const [number, setNumber] = useState("");
  const [change, setChange] = useState<TaxChange | null>(null);

  const list = registrations.data?.registrations ?? [];
  const mayChange = registrations.data?.can_configure ?? false;
  const options = enableOptions(
    packs.data?.packs ?? [],
    list,
    preferences.data?.country ?? "",
  );
  const chosen = options.find((option) => option.value === picked);

  const command = useSalesCommand({
    prefix: "tax-registration",
    run: (key) =>
      changeRegistration(
        enabling && chosen
          ? { kind: "enable", option: chosen, number }
          : change!,
        key,
      ),
    fallback: "The registration was not changed.",
    success: "Tax registration saved",
    onDone: () => {
      setEnabling(false);
      setPicked("");
      setNumber("");
      setChange(null);
      return invalidateTaxWrites(client, tenant);
    },
  });
  const ask = (
    kind: "update" | "disable",
    registration: TaxRegistration,
  ): void => {
    setChange({ kind, registration });
    const name = nameOf(registration);
    if (kind === "update")
      confirmFirst(`Update ${name}?`, "Update", command.start);
    else
      confirmFirst(
        `Turn off ${name} and its ${registration.active_code_count} tax codes?`,
        "Turn off",
        command.start,
        { destructive: true },
      );
  };

  return (
    <>
      <DataCard
        icon="shield"
        title="Registrations"
        loading={registrations.isLoading}
        error={
          registrations.error
            ? { message: queryError(registrations.error) }
            : null
        }
        onRetry={() => void registrations.refetch()}
        empty={{ title: "No tax registrations yet" }}
        footer={
          mayChange && options.length > 0 ? (
            <Button variant="secondary" onPress={() => setEnabling(true)}>
              Turn on a registration
            </Button>
          ) : undefined
        }
      >
        {list.map((registration) => (
          <View key={registration.id}>
            <ListRow
              title={nameOf(registration)}
              subtitle={[
                registration.registration_number,
                `Version ${registration.pack_version}`,
              ]
                .filter(Boolean)
                .join(" · ")}
              status={
                registration.is_active
                  ? { label: "On", tone: "success" }
                  : { label: "Off", tone: "neutral" }
              }
            />
            {mayChange && registration.is_active ? (
              <View style={{ flexDirection: "row", gap: 10 }}>
                {registration.update_available ? (
                  <Button
                    size="sm"
                    variant="secondary"
                    disabled={command.pending}
                    onPress={() => ask("update", registration)}
                  >
                    Update
                  </Button>
                ) : null}
                <Button
                  size="sm"
                  variant="ghost"
                  disabled={command.pending}
                  onPress={() => ask("disable", registration)}
                >
                  Turn off
                </Button>
              </View>
            ) : null}
          </View>
        ))}
      </DataCard>
      {command.error && !enabling ? (
        <Notice tone={command.unknown ? "warning" : "danger"}>
          {command.error}
        </Notice>
      ) : null}
      <CommandSheet
        open={enabling}
        title="Turn on a registration"
        confirm="Turn on"
        ready={chosen !== undefined}
        command={command}
        onClose={() => setEnabling(false)}
      >
        {(locked) => (
          <>
            <SearchPicker
              label="Registration"
              placeholder="Choose one"
              value={picked}
              options={options.map(({ value, label }) => ({ value, label }))}
              onChange={setPicked}
            />
            <FormField
              label={chosen?.pack.registration_label ?? "Registration number"}
            >
              <TextField
                accessibilityLabel="Registration number"
                autoCapitalize="characters"
                editable={!locked}
                placeholder="Optional"
                value={number}
                onChangeText={setNumber}
              />
            </FormField>
          </>
        )}
      </CommandSheet>
    </>
  );
}
