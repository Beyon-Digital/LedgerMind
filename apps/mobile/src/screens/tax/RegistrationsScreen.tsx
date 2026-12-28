//! Tax registrations: which are on in this workspace, turning one on or off, and
//! moving one to newer rules.

import React, { useState } from "react";
import { View } from "react-native";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { taxV2Api, type TaxRegistration } from "@finops/api-client";
import {
  Button,
  Card,
  EmptyState,
  ErrorState,
  ListRow,
  Notice,
} from "@finops/ui-native";

import { ScreenShell } from "../../components/shell";
import { RowsSkeleton } from "../../components/skeletons";
import { getPreferences } from "../../lib/preferences";
import { invalidateTaxWrites, stale, workspaceKeys } from "../../lib/query";
import {
  changeRegistration,
  enableOptions,
  type TaxChange,
} from "../../lib/setup-commands";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import { confirmFirst, useSalesCommand } from "../sales/parts";
import { RegistrationWizard } from "./RegistrationWizard";

const nameOf = (r: TaxRegistration) =>
  `${r.display_name ?? r.pack_id} · ${r.jurisdiction}`;

export function RegistrationsScreen({
  adding = false,
}: {
  /** Opened to add one. */
  adding?: boolean;
}): React.JSX.Element {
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
  const [enabling, setEnabling] = useState(adding);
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

  const stop = () => {
    if (command.pending) return;
    command.clear();
    setEnabling(false);
  };
  if (enabling && (options.length > 0 || command.error))
    return (
      <RegistrationWizard
        options={options}
        picked={picked}
        onPick={setPicked}
        number={number}
        onNumber={setNumber}
        command={command}
        onExit={stop}
      />
    );

  return (
    <ScreenShell
      route="/tax/registrations"
      title="Registrations"
      headerAction={
        mayChange && options.length > 0
          ? {
              icon: "plus",
              label: "Add a registration",
              onPress: () => setEnabling(true),
            }
          : undefined
      }
    >
      {registrations.isLoading ||
      // Opened to add one: what can be added is still on its way.
      (enabling && (packs.isLoading || preferences.isLoading)) ? (
        <RowsSkeleton label="Loading registrations" />
      ) : registrations.error ? (
        <ErrorState
          title="Couldn’t load the registrations"
          body={queryError(registrations.error)}
          onRetry={() => void registrations.refetch()}
        />
      ) : list.length === 0 ? (
        <EmptyState
          icon="shield"
          title="No registrations yet"
          action={
            mayChange && options.length > 0 ? (
              <Button onPress={() => setEnabling(true)}>
                Add registration
              </Button>
            ) : undefined
          }
        />
      ) : (
        list.map((registration) => (
          <Card key={registration.id}>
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
              <View style={{ flexDirection: "row", gap: 10, marginTop: 4 }}>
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
          </Card>
        ))
      )}
      {command.error ? (
        <Notice tone={command.unknown ? "warning" : "danger"}>
          {command.error}
        </Notice>
      ) : null}
    </ScreenShell>
  );
}
