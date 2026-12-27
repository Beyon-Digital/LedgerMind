//! Items → Turnaround: what to reorder, how fast stock turns, how long orders
//! and purchases take, and how old the stock is. A figure that cannot be stated
//! reads "Not enough activity", never zero.

import React, { useState } from "react";
import { View } from "react-native";
import { useQuery } from "@tanstack/react-query";
import { formatAmount, businessToday } from "@finops/api-client";
import {
  Button,
  FilterChips,
  FormField,
  Kv,
  NativeRow,
  NText,
  Segmented,
  type FilterChip,
} from "@finops/ui-native";

import { SearchPicker } from "../../components/search-picker";
import { ScreenShell } from "../../components/shell";
import { Sheet } from "../../components/sheet";
import { useBaseCurrency } from "../../lib/base-currency";
import {
  bucketName,
  cycleSentence,
  daysText,
  exceptionSentence,
  getOrderCycle,
  getPoCycle,
  getReorderSuggestions,
  getStockAging,
  getTurnaround,
  leadTimeText,
  listStockItems,
  listWarehouses,
  NOT_ENOUGH_ACTIVITY,
  PERIODS,
  periodRange,
  suiteKeys,
  trimZeros,
  type AgingRow,
  type Period,
  type Range,
  type ReorderLine,
  type Scope,
} from "../../lib/items";
import { stale } from "../../lib/query";
import { useActiveTenant } from "../../lib/ui-hooks";
import { ListBody, styles } from "../items/parts";
import { ReorderSheet } from "./ReorderSheet";

type Report = "reorder" | "turns" | "orders" | "purchases" | "age";

const REPORTS: FilterChip<Report>[] = [
  { value: "reorder", label: "Needs reordering", icon: "procurement" },
  { value: "turns", label: "Stock turns", icon: "refresh" },
  { value: "orders", label: "Order to delivery", icon: "send" },
  { value: "purchases", label: "Purchase order to receipt", icon: "inbox" },
  { value: "age", label: "Stock by age", icon: "clock" },
];

function useReport<T>(
  report: string,
  scope: Scope | Range,
  read: (signal: AbortSignal) => Promise<T>,
) {
  const tenant = useActiveTenant();
  return useQuery({
    queryKey: suiteKeys(tenant).turnaround(report, scope),
    staleTime: stale.reports,
    queryFn: ({ signal }) => read(signal),
  });
}

function ReorderReport({ scope }: { scope: Scope }): React.JSX.Element {
  const [open, setOpen] = useState<ReorderLine | null>(null);
  const query = useReport("reorder", scope, (signal) =>
    getReorderSuggestions(scope, { signal }),
  );
  const items = query.data?.items ?? [];
  const exceptions = query.data?.exceptions ?? [];
  return (
    <>
      <ListBody
        loading={query.isPending}
        error={query.error}
        errorTitle="The reorder list could not be loaded"
        onRefresh={() => query.refetch()}
        empty={
          items.length || exceptions.length
            ? null
            : { icon: "success", title: "Nothing to reorder." }
        }
      >
        {items.map((line) => (
          <NativeRow
            key={`${line.item_id}:${line.warehouse_id}`}
            title={line.item_name}
            subtitle={`${line.sku} · ${line.warehouse_name} · Projected ${trimZeros(line.projected)} ${line.uom}, reorder point ${trimZeros(line.reorder_point)} ${line.uom}`}
            value={
              line.suggested_qty
                ? `Order ${trimZeros(line.suggested_qty)} ${line.uom}`
                : "Nothing to order"
            }
            onPress={() => setOpen(line)}
          />
        ))}
        {exceptions.map((e) => (
          <NativeRow
            key={`${e.item_id}:${e.warehouse_id}`}
            title={`${e.item_name} at ${e.warehouse_name}`}
            subtitle={exceptionSentence(e)}
            value="Cannot be judged"
          />
        ))}
      </ListBody>
      {open ? <ReorderSheet line={open} onClose={() => setOpen(null)} /> : null}
    </>
  );
}

function TurnsReport({ range }: { range: Range }): React.JSX.Element {
  const base = useBaseCurrency();
  const query = useReport("turns", range, (signal) =>
    getTurnaround(range, { signal }),
  );
  const f = query.data;
  return (
    <ListBody
      loading={query.isPending}
      error={query.error}
      errorTitle="Stock turns could not be loaded"
      onRefresh={() => query.refetch()}
    >
      {f ? (
        <>
          <NativeRow
            title="Stock turns"
            subtitle={`${f.from} to ${f.to}`}
            value={f.turns ?? NOT_ENOUGH_ACTIVITY}
          />
          <NativeRow
            title="Days on hand"
            value={
              f.days_on_hand === null
                ? NOT_ENOUGH_ACTIVITY
                : daysText(f.days_on_hand)
            }
          />
          <NativeRow
            title="Cost of goods sold"
            amount={formatAmount(f.cogs, base)}
          />
          <NativeRow
            title="Average stock value"
            amount={formatAmount(f.average_value, base)}
          />
        </>
      ) : null}
    </ListBody>
  );
}

function CycleReportList({
  report,
  label,
  range,
  withLead,
  emptyMessage,
}: {
  report: "orders" | "purchases";
  label: string;
  range: Range;
  withLead: boolean;
  emptyMessage: string;
}): React.JSX.Element {
  const query = useReport(report, range, (signal) =>
    (withLead ? getPoCycle : getOrderCycle)(range, { signal }),
  );
  const data = query.data;
  const groups =
    data && (data.groups.length > 1 || withLead) ? data.groups : [];
  return (
    <ListBody
      loading={query.isPending}
      error={query.error}
      errorTitle={`${label} could not be loaded`}
      onRefresh={() => query.refetch()}
      empty={data?.overall ? null : { icon: "clock", title: emptyMessage }}
    >
      {data?.overall ? (
        <NativeRow
          title="Overall"
          subtitle={`${cycleSentence(data.overall)}.`}
        />
      ) : null}
      {groups.map((group) => (
        <NativeRow
          key={group.item_id ?? "no-item"}
          title={group.item_name ?? "Items not tracked in stock"}
          subtitle={[
            group.sku,
            cycleSentence(group),
            withLead
              ? `Declared lead time: ${leadTimeText(group.declared_lead_time_min_days, group.declared_lead_time_max_days)}`
              : null,
          ]
            .filter(Boolean)
            .join(" · ")}
        />
      ))}
    </ListBody>
  );
}

function AgeReport({ scope }: { scope: Scope }): React.JSX.Element {
  const base = useBaseCurrency();
  const [open, setOpen] = useState<AgingRow | null>(null);
  const query = useReport("age", scope, (signal) =>
    getStockAging(scope, { signal }),
  );
  const data = query.data;
  return (
    <>
      <ListBody
        loading={query.isPending}
        error={query.error}
        errorTitle="Stock by age could not be loaded"
        onRefresh={() => query.refetch()}
        empty={
          data?.row_count
            ? null
            : { icon: "inventory", title: "No stock is on hand." }
        }
      >
        {data?.buckets.map((bucket, index) => (
          <NativeRow
            key={bucket.label}
            title={bucketName(index)}
            subtitle={`All stock on hand at ${data.as_of}`}
            amount={formatAmount(bucket.value, base)}
          />
        ))}
        {data?.rows.map((row) => (
          <NativeRow
            key={`${row.item_id}:${row.warehouse_id}`}
            title={row.item_name}
            subtitle={`${row.sku} · ${row.warehouse_name} · ${trimZeros(row.qty_on_hand)} ${row.uom}`}
            amount={formatAmount(row.value_on_hand, base)}
            onPress={() => setOpen(row)}
          />
        ))}
        {data?.truncated ? (
          <NativeRow
            title={`Showing ${data.rows.length} of ${data.row_count} items.`}
          />
        ) : null}
      </ListBody>
      {open ? (
        <Sheet
          open
          title={`${open.item_name} at ${open.warehouse_name}`}
          onClose={() => setOpen(null)}
        >
          {open.buckets.map((bucket, index) => (
            <Kv
              key={bucket.label}
              label={bucketName(index)}
              value={`${formatAmount(bucket.value, base)} · ${trimZeros(bucket.qty)} ${open.uom}`}
            />
          ))}
        </Sheet>
      ) : null}
    </>
  );
}

export function TurnaroundScreen(): React.JSX.Element {
  const tenant = useActiveTenant();
  const [today] = useState(() => businessToday());
  const [report, setReport] = useState<Report>("reorder");
  const [period, setPeriod] = useState<Period>("30");
  const [warehouse, setWarehouse] = useState("");
  const [item, setItem] = useState("");
  const [filtering, setFiltering] = useState(false);
  const keys = suiteKeys(tenant);
  const warehouses = useQuery({
    queryKey: keys.warehouses(),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listWarehouses({ signal }),
  });
  const items = useQuery({
    queryKey: keys.stockItems(),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listStockItems({ signal }),
  });
  const scope: Scope = {
    ...(warehouse ? { warehouse_id: warehouse } : {}),
    ...(item ? { item_id: item } : {}),
  };
  const range: Range = { ...periodRange(period, today), ...scope };
  const warehouseOptions = (warehouses.data ?? []).map((w) => ({
    value: w.warehouse_id,
    label: w.name,
  }));
  const itemOptions = (items.data ?? []).map((i) => ({
    value: i.item_id,
    label: i.name,
    subtitle: i.sku,
  }));
  const summary = [
    PERIODS.find((p) => p.value === period)?.label,
    warehouseOptions.find((w) => w.value === warehouse)?.label ??
      "All warehouses",
    itemOptions.find((i) => i.value === item)?.label ?? "All items",
  ].join(", ");

  return (
    <ScreenShell
      route="/inventory/turnaround"
      title="Turnaround"
      scroll={false}
      bleed
      headerActions={[
        {
          icon: "filter",
          label: "Filters",
          onPress: () => setFiltering(true),
        },
      ]}
    >
      <View style={styles.padded}>
        <NText variant="small" color="secondary">
          {summary}
        </NText>
        <FilterChips options={REPORTS} value={report} onChange={setReport} />
      </View>
      {report === "reorder" ? <ReorderReport scope={scope} /> : null}
      {report === "turns" ? <TurnsReport range={range} /> : null}
      {report === "orders" ? (
        <CycleReportList
          key="orders"
          report="orders"
          label="Order to delivery"
          range={range}
          withLead={false}
          emptyMessage="No completed sales lines."
        />
      ) : null}
      {report === "purchases" ? (
        <CycleReportList
          key="purchases"
          report="purchases"
          label="Purchase order to receipt"
          range={range}
          withLead
          emptyMessage="No completed purchase lines."
        />
      ) : null}
      {report === "age" ? <AgeReport scope={scope} /> : null}
      <Sheet
        open={filtering}
        title="Filters"
        onClose={() => setFiltering(false)}
        footer={<Button onPress={() => setFiltering(false)}>Done</Button>}
      >
        <FormField label="Period">
          <Segmented<Period>
            value={period}
            onChange={setPeriod}
            options={[...PERIODS]}
          />
        </FormField>
        <FormField label="Warehouse">
          <SearchPicker
            label="Warehouse"
            value={warehouse}
            placeholder="All warehouses"
            clearLabel="All warehouses"
            options={warehouseOptions}
            onChange={setWarehouse}
          />
        </FormField>
        <FormField label="Item">
          <SearchPicker
            label="Item"
            value={item}
            placeholder="All items"
            clearLabel="All items"
            options={itemOptions}
            onChange={setItem}
          />
        </FormField>
      </Sheet>
    </ScreenShell>
  );
}
