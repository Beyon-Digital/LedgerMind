//! Items → Warehouses: where stock is kept. A row opens the warehouse's
//! locations, where one can be added or the warehouse deactivated.

import React, { useState } from "react";
import { Alert, View } from "react-native";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { formatAmount } from "@finops/api-client";
import { Button, Kv, NativeRow, NText } from "@finops/ui-native";

import { ScreenShell } from "../../components/shell";
import { Sheet } from "../../components/sheet";
import { useBaseCurrency } from "../../lib/base-currency";
import { usePrimaryBook } from "../../lib/finance";
import {
  codeError,
  COSTING_METHOD,
  createLocation,
  createWarehouse,
  deactivateWarehouse,
  getStockDefaults,
  listLocations,
  listWarehouses,
  refusalSentence,
  suiteKeys,
  useAttempt,
  useCan,
  type Location,
  type Warehouse,
} from "../../lib/items";
import { stale } from "../../lib/query";
import { useActiveTenant } from "../../lib/ui-hooks";
import { Field, InlineError, ListBody, styles } from "../items/parts";
import { CostingMethodSetup } from "./CostingMethodSetup";

function useSuiteWrite(prefix: string, success: string, done: () => void) {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const attempt = useAttempt(prefix);
  return useMutation({
    meta: { success },
    mutationFn: (write: (key: string) => Promise<unknown>) =>
      write(attempt.key()),
    onSuccess: async () => {
      attempt.settle();
      await client.invalidateQueries({ queryKey: suiteKeys(tenant).root });
      done();
    },
    onError: (reason) => attempt.settle(reason),
  });
}

function NewWarehouseSheet({
  onClose,
}: {
  onClose: () => void;
}): React.JSX.Element {
  const [code, setCode] = useState("");
  const [name, setName] = useState("");
  const [submitted, setSubmitted] = useState(false);
  const save = useSuiteWrite("warehouse", "Warehouse added", onClose);
  const errors = {
    code: codeError(code),
    name: name.trim() ? null : "Enter a name.",
  };
  return (
    <Sheet
      open
      title="New warehouse"
      onClose={onClose}
      footer={
        <Button
          loading={save.isPending}
          onPress={() => {
            setSubmitted(true);
            if (errors.code || errors.name) return;
            save.mutate((key) =>
              createWarehouse({ code: code.trim(), name: name.trim() }, key),
            );
          }}
        >
          Create warehouse
        </Button>
      }
    >
      <Field
        label="Code"
        value={code}
        onChangeText={setCode}
        autoCapitalize="characters"
        maxLength={32}
        error={submitted ? errors.code : null}
      />
      <Field
        label="Name"
        value={name}
        onChangeText={setName}
        maxLength={200}
        error={submitted ? errors.name : null}
      />
      <InlineError
        message={
          save.error
            ? refusalSentence(
                save.error,
                "The warehouse could not be created. Try again.",
              )
            : null
        }
      />
    </Sheet>
  );
}

function WarehouseSheet({
  warehouse,
  locations,
  onClose,
}: {
  warehouse: Warehouse;
  locations: Location[];
  onClose: () => void;
}): React.JSX.Element {
  const can = useCan();
  const [code, setCode] = useState("");
  const [submitted, setSubmitted] = useState(false);
  const add = useSuiteWrite("location", "Location added", () => {
    setCode("");
    setSubmitted(false);
  });
  const stop = useSuiteWrite(
    "warehouse-deactivate",
    "Warehouse deactivated",
    onClose,
  );
  const active = warehouse.lifecycle === "ACTIVE";
  const failed = add.error ?? stop.error;
  const confirm = () =>
    Alert.alert(
      `Deactivate ${warehouse.name}?`,
      `This cannot be undone: ${warehouse.code} stops taking stock.`,
      [
        { text: "Cancel", style: "cancel" },
        {
          text: "Deactivate warehouse",
          style: "destructive",
          onPress: () =>
            stop.mutate((key) =>
              deactivateWarehouse(warehouse.warehouse_id, key),
            ),
        },
      ],
    );

  return (
    <Sheet open title={warehouse.name} onClose={onClose}>
      <Kv label="Status" value={active ? "Active" : "Inactive"} />
      {locations.map((location) => (
        <Kv
          key={location.location_id}
          label="Location"
          value={`${location.code}${location.is_default ? " (default)" : ""}`}
        />
      ))}
      {active && can("inventory.location.create") ? (
        <View style={{ marginTop: 12 }}>
          <Field
            label="New location code"
            value={code}
            onChangeText={setCode}
            autoCapitalize="characters"
            maxLength={32}
            error={submitted ? codeError(code) : null}
          />
          <Button
            variant="secondary"
            loading={add.isPending}
            onPress={() => {
              setSubmitted(true);
              if (codeError(code)) return;
              add.mutate((key) =>
                createLocation(
                  {
                    warehouse_id: warehouse.warehouse_id,
                    code: code.trim(),
                  },
                  key,
                ),
              );
            }}
          >
            Add location
          </Button>
        </View>
      ) : null}
      <InlineError
        message={
          failed
            ? refusalSentence(failed, "It could not be saved. Try again.")
            : null
        }
      />
      {active && can("inventory.warehouse.deactivate") ? (
        <Button
          variant="danger"
          loading={stop.isPending}
          onPress={confirm}
          style={{ marginTop: 12 }}
        >
          Deactivate
        </Button>
      ) : null}
    </Sheet>
  );
}

export function WarehousesScreen(): React.JSX.Element {
  const tenant = useActiveTenant();
  const base = useBaseCurrency();
  const can = useCan();
  const keys = suiteKeys(tenant);
  const bookId = usePrimaryBook().data ?? null;
  const warehouses = useQuery({
    queryKey: keys.warehouses(),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listWarehouses({ signal }),
  });
  const locations = useQuery({
    queryKey: keys.locations(),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listLocations({ signal }),
  });
  const defaults = useQuery({
    queryKey: keys.stockDefaults(bookId),
    staleTime: stale.accounts,
    enabled: bookId != null,
    queryFn: ({ signal }) => getStockDefaults(bookId as string, { signal }),
  });
  const [creating, setCreating] = useState(false);
  const [openId, setOpenId] = useState<string | null>(null);
  const rows = warehouses.data ?? [];
  const open = rows.find((w) => w.warehouse_id === openId);
  const placesOf = (id: string) =>
    (locations.data ?? []).filter((l) => l.warehouse_id === id);
  const policy = defaults.data?.costing_policy ?? null;
  const create = can("inventory.warehouse.create");

  return (
    <ScreenShell
      route="/inventory/warehouses"
      title="Warehouses"
      scroll={false}
      bleed
      headerActions={
        create
          ? [
              {
                icon: "plus",
                label: "New warehouse",
                onPress: () => setCreating(true),
              },
            ]
          : []
      }
    >
      {bookId && defaults.data && !policy ? (
        <View style={styles.padded}>
          <CostingMethodSetup bookId={bookId} />
        </View>
      ) : null}
      {policy ? (
        <NText variant="small" color="secondary" style={styles.padded}>
          {`${policy.method === COSTING_METHOD.value ? COSTING_METHOD.label : "Costing method set"} from ${policy.effective_from}`}
        </NText>
      ) : null}
      <ListBody
        loading={warehouses.isPending}
        error={warehouses.error ?? locations.error}
        errorTitle="Warehouses could not be loaded"
        onRefresh={() =>
          Promise.all([
            warehouses.refetch(),
            locations.refetch(),
            defaults.refetch(),
          ])
        }
        empty={
          rows.length
            ? null
            : {
                icon: "workspace",
                title: "No warehouses yet.",
                action: create ? (
                  <Button onPress={() => setCreating(true)}>
                    New warehouse
                  </Button>
                ) : undefined,
              }
        }
      >
        {rows.map((w) => (
          <NativeRow
            key={w.warehouse_id}
            title={w.name}
            subtitle={`${w.code} · ${w.location_count} ${
              w.location_count === 1 ? "location" : "locations"
            } · On hand ${formatAmount(w.on_hand_value, base)}`}
            value={w.lifecycle === "ACTIVE" ? "Active" : "Inactive"}
            onPress={() => setOpenId(w.warehouse_id)}
          />
        ))}
      </ListBody>
      {creating ? (
        <NewWarehouseSheet onClose={() => setCreating(false)} />
      ) : null}
      {open ? (
        <WarehouseSheet
          key={open.warehouse_id}
          warehouse={open}
          locations={placesOf(open.warehouse_id)}
          onClose={() => setOpenId(null)}
        />
      ) : null}
    </ScreenShell>
  );
}
