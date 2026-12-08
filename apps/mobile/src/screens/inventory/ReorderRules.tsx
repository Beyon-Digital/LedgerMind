//! A stock item's reorder rules: one per warehouse, each saying where the item
//! stands against it. Adding, changing and removing run
//! `inventory.replenishment.set` under the version the person read.

import React, { useState } from "react";
import { Alert, Pressable, View } from "react-native";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Button, DataCard, NText, useTheme } from "@finops/ui-native";

import { SearchPicker } from "../../components/search-picker";
import { Sheet } from "../../components/sheet";
import {
  exceptionSentence,
  getReorderRules,
  listWarehouses,
  projectionSentence,
  refusalSentence,
  ruleSentence,
  setReplenishment,
  suiteKeys,
  trimZeros,
  useAttempt,
  useCan,
  validateRule,
  type ReorderLine,
  type Warehouse,
} from "../../lib/items";
import { usePartyOptions } from "../../lib/pickers";
import { stale } from "../../lib/query";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import { Field, InlineError } from "../items/parts";

interface Item {
  itemId: string;
  itemName: string;
  uom: string;
}

const standing = (line: ReorderLine): string =>
  line.due
    ? `Reorder due. ${line.suggested_qty ? `Order ${trimZeros(line.suggested_qty)} ${line.uom}.` : "Nothing to order."}`
    : "Above the reorder point.";

export function ReorderRules(item: Item): React.JSX.Element {
  const { colors } = useTheme();
  const tenant = useActiveTenant();
  const may = useCan()("inventory.replenishment.set");
  const rules = useQuery({
    queryKey: [...suiteKeys(tenant).root, "reorder-rules", item.itemId],
    staleTime: stale.overview,
    queryFn: ({ signal }) => getReorderRules(item.itemId, { signal }),
  });
  const warehouses = useQuery({
    queryKey: suiteKeys(tenant).warehouses(),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listWarehouses({ signal }),
  });
  /** `null` is closed, `"add"` a new rule, otherwise the rule being changed. */
  const [editing, setEditing] = useState<ReorderLine | "add" | null>(null);

  const lines = rules.data?.items ?? [];
  const exceptions = rules.data?.exceptions ?? [];
  const taken = new Set([...lines, ...exceptions].map((l) => l.warehouse_id));
  const free = (warehouses.data ?? []).filter(
    (w) => w.lifecycle === "ACTIVE" && !taken.has(w.warehouse_id),
  );
  const add =
    may && free.length > 0 ? (
      <Button variant="secondary" icon="plus" onPress={() => setEditing("add")}>
        Add a reorder rule
      </Button>
    ) : undefined;
  const none = lines.length + exceptions.length === 0;
  const error = rules.error ?? warehouses.error;

  return (
    <>
      <DataCard
        icon="automation"
        title="Reorder rules"
        loading={rules.isLoading}
        error={error ? { message: queryError(error) } : null}
        onRetry={() => {
          void rules.refetch();
          void warehouses.refetch();
        }}
        empty={{ title: "No reorder rules yet", action: add }}
        footer={none ? undefined : add}
      >
        {[
          ...lines.map((line) => (
            <Pressable
              key={line.warehouse_id}
              accessibilityRole={may ? "button" : undefined}
              accessibilityLabel={
                may
                  ? `Change the reorder rule at ${line.warehouse_name}`
                  : undefined
              }
              disabled={!may}
              onPress={() => setEditing(line)}
              style={{ paddingVertical: 10, gap: 2 }}
            >
              <NText variant="strong" color={colors.textPrimary}>
                {line.warehouse_name}
              </NText>
              <NText
                variant="small"
                color={line.due ? colors.textPrimary : colors.textSecondary}
              >
                {standing(line)}
              </NText>
              <NText variant="small" color={colors.textTertiary}>
                {ruleSentence(line)}
              </NText>
              <NText variant="small" color={colors.textTertiary}>
                {`Projected available ${trimZeros(line.projected)} ${line.uom}: ${projectionSentence(line)}`}
              </NText>
            </Pressable>
          )),
          ...exceptions.map((exception) => (
            <View
              key={exception.warehouse_id}
              style={{ paddingVertical: 10, gap: 2 }}
            >
              <NText variant="strong" color={colors.textPrimary}>
                {exception.warehouse_name}
              </NText>
              <NText variant="small" color={colors.textSecondary}>
                {`Cannot be judged. ${exceptionSentence(exception)}`}
              </NText>
            </View>
          )),
        ]}
      </DataCard>
      {editing ? (
        <RuleSheet
          item={item}
          rule={editing === "add" ? null : editing}
          warehouses={free}
          onClose={() => setEditing(null)}
        />
      ) : null}
    </>
  );
}

function RuleSheet({
  item,
  rule,
  warehouses,
  onClose,
}: {
  item: Item;
  rule: ReorderLine | null;
  warehouses: Warehouse[];
  onClose: () => void;
}): React.JSX.Element {
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const vendors = usePartyOptions("VENDOR");
  const [values, setValues] = useState(() => ({
    warehouseId:
      rule?.warehouse_id ??
      (warehouses.length === 1 ? warehouses[0]!.warehouse_id : ""),
    point: rule ? trimZeros(rule.reorder_point) : "",
    qty: rule ? trimZeros(rule.reorder_qty) : "",
    lead: rule ? String(rule.lead_time_days) : "0",
  }));
  const [vendor, setVendor] = useState(rule?.preferred_vendor_party_id ?? "");
  const [submitted, setSubmitted] = useState(false);
  const attempt = useAttempt("replenishment");
  const patch = (next: Partial<typeof values>) =>
    setValues((v) => ({ ...v, ...next }));
  const found = validateRule(values);
  const show = (problem: string | null) => (submitted ? problem : null);

  const write = useMutation({
    mutationFn: (clear: boolean) => {
      const target = {
        item_id: item.itemId,
        warehouse_id: values.warehouseId,
        expected_version: rule?.rule_version ?? 0,
      };
      return setReplenishment(
        clear
          ? { ...target, clear: true }
          : {
              ...target,
              reorder_point: trimZeros(values.point.trim()),
              reorder_qty: trimZeros(values.qty.trim()),
              lead_time_days: Number(values.lead.trim()),
              preferred_vendor_party_id: vendor || null,
            },
        attempt.key(),
      );
    },
    onSuccess: async () => {
      attempt.settle();
      await client.invalidateQueries({ queryKey: suiteKeys(tenant).root });
      onClose();
    },
    onError: (reason) => attempt.settle(reason),
  });

  const options =
    vendor && !vendors.some((o) => o.value === vendor)
      ? [{ value: vendor, label: rule?.vendor_name ?? "Vendor" }, ...vendors]
      : vendors;
  const remove = () =>
    Alert.alert(
      `Remove the reorder rule for ${item.itemName} at ${rule?.warehouse_name}?`,
      undefined,
      [
        { text: "Keep rule", style: "cancel" },
        {
          text: "Remove rule",
          style: "destructive",
          onPress: () => write.mutate(true),
        },
      ],
    );

  return (
    <Sheet
      open
      title={rule ? "Change reorder rule" : "Add a reorder rule"}
      subtitle={rule?.warehouse_name}
      onClose={onClose}
      footer={
        <>
          {rule ? (
            <Button variant="ghost" disabled={write.isPending} onPress={remove}>
              Remove rule
            </Button>
          ) : null}
          <Button
            loading={write.isPending}
            disabled={write.isPending}
            onPress={() => {
              setSubmitted(true);
              write.reset();
              if (!Object.values(found).some(Boolean)) write.mutate(false);
            }}
          >
            Save rule
          </Button>
        </>
      }
    >
      {rule ? null : (
        <>
          <SearchPicker
            label="Warehouse"
            placeholder="Choose a warehouse"
            value={values.warehouseId}
            options={warehouses.map((w) => ({
              value: w.warehouse_id,
              label: w.name,
            }))}
            onChange={(warehouseId) => patch({ warehouseId })}
          />
          <InlineError message={show(found.warehouse)} />
        </>
      )}
      <Field
        label={`Reorder point (${item.uom})`}
        value={values.point}
        onChangeText={(point) => patch({ point })}
        keyboardType="decimal-pad"
        error={show(found.point)}
      />
      <Field
        label={`Reorder quantity (${item.uom})`}
        value={values.qty}
        onChangeText={(qty) => patch({ qty })}
        keyboardType="decimal-pad"
        error={show(found.qty)}
      />
      <Field
        label="Lead time (days)"
        value={values.lead}
        onChangeText={(lead) => patch({ lead })}
        keyboardType="number-pad"
        error={show(found.lead)}
      />
      <SearchPicker
        label="Preferred vendor"
        placeholder="No preferred vendor"
        clearLabel="No preferred vendor"
        value={vendor}
        options={options}
        onChange={setVendor}
      />
      <InlineError
        message={
          write.error
            ? refusalSentence(write.error, "The rule could not be saved.")
            : null
        }
      />
    </Sheet>
  );
}
