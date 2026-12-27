//! Turnaround: what to reorder, how fast stock turns, how old it is, and how long
//! orders and purchases take. Every figure is computed from the stock movements
//! and the order records, never from journal balances, and one that cannot be
//! stated reads "Not enough activity" instead of zero. Nothing here shows an id.

import { useMemo, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { PageHeader } from "@finops/ui";
import {
  Button,
  ChoiceTiles,
  Disclosure,
  EntityPicker,
  Field,
  InlineError,
  Select,
  Skeleton,
  type ChoiceOption,
} from "@finops/ui/primitives";

import { stale } from "../../lib/query";
import { queryError } from "../../lib/ui-hooks";
import { AgingSection } from "./AgingSection";
import { CycleSection } from "./CycleSection";
import { IconFact } from "./IconFact";
import { searchItemChoices, type ItemChoice } from "./items";
import { ReorderList } from "./ReorderList";
import {
  getOrderCycle,
  getPoCycle,
  getReorderSuggestions,
  getStockAging,
  getTurnaround,
  turnaroundKeys,
  type Range,
  type Scope,
} from "./turnaroundApi";
import { PERIODS, daysOnHandText, periodRange, turnsText, type Period } from "./turnaroundModel";
import { useWarehouseNames } from "./warehouses";
import { useBaseCurrency } from "../../lib/base-currency";
import { formatAmount, businessToday } from "@finops/api-client";

export const TURNAROUND_PATH = "/app/tools/inventory/turnaround";

const ALL = "__all__";

/** The five reads, one open at a time. */
type Report = "reorder" | "turns" | "orders" | "purchases" | "age";

const REPORTS: ReadonlyArray<ChoiceOption<Report>> = [
  { value: "reorder", label: "Needs reordering", icon: "procurement" },
  { value: "turns", label: "Stock turns", icon: "refresh" },
  { value: "orders", label: "Order to delivery", icon: "send" },
  { value: "purchases", label: "Purchase order to receipt", icon: "inbox" },
  { value: "age", label: "Stock by age", icon: "clock" },
];

function Measure({
  icon,
  label,
  value,
  muted,
}: {
  icon: React.ComponentProps<typeof IconFact>["icon"];
  label: string;
  value: string;
  muted?: boolean;
}): React.JSX.Element {
  return (
    <IconFact
      icon={icon}
      label={label}
      valueClassName={`text-xl font-semibold tabular-nums ${muted ? "text-text-2" : "text-text"}`}
    >
      {value}
    </IconFact>
  );
}

export function TurnaroundPage(): React.JSX.Element {
  const base = useBaseCurrency();
  const [today] = useState(() => businessToday());
  const [report, setReport] = useState<Report>("reorder");
  const [period, setPeriod] = useState<Period>("30");
  const [warehouse, setWarehouse] = useState<string>(ALL);
  const [item, setItem] = useState<ItemChoice | null>(null);
  const warehouses = useWarehouseNames();

  const scope: Scope = useMemo(
    () => ({
      ...(warehouse === ALL ? {} : { warehouse_id: warehouse }),
      ...(item ? { item_id: item.id } : {}),
    }),
    [warehouse, item],
  );
  const range: Range = useMemo(
    () => ({ ...periodRange(period, today), ...scope }),
    [period, today, scope],
  );

  const suggestions = useQuery({
    queryKey: turnaroundKeys.suggestions({ ...scope, dueOnly: true }),
    staleTime: stale.overview,
    queryFn: ({ signal }) => getReorderSuggestions({ ...scope, due_only: true }, { signal }),
  });
  const figures = useQuery({
    queryKey: turnaroundKeys.figures(range),
    staleTime: stale.reports,
    queryFn: ({ signal }) => getTurnaround(range, { signal }),
  });
  const orderCycle = useQuery({
    queryKey: turnaroundKeys.orderCycle(range),
    staleTime: stale.reports,
    queryFn: ({ signal }) => getOrderCycle(range, { signal }),
  });
  const poCycle = useQuery({
    queryKey: turnaroundKeys.poCycle(range),
    staleTime: stale.reports,
    queryFn: ({ signal }) => getPoCycle(range, { signal }),
  });
  const aging = useQuery({
    queryKey: turnaroundKeys.aging(scope),
    staleTime: stale.reports,
    queryFn: ({ signal }) => getStockAging({ ...scope, limit: 100 }, { signal }),
  });

  const warehouseOptions = [
    { value: ALL, label: "All warehouses" },
    ...[...warehouses.values()].map((w) => ({ value: w.warehouse_id, label: w.name })),
  ];
  const f = figures.data;
  const filtersSummary = [
    PERIODS.find((p) => p.value === period)?.label ?? "",
    warehouse === ALL ? "" : (warehouses.get(warehouse)?.name ?? ""),
    item?.label ?? "",
  ]
    .filter(Boolean)
    .join(", ");

  return (
    <div className="lm-page">
      <PageHeader title="Turnaround" />
      <div className="mt-4 flex max-w-app flex-col gap-6 px-2">
        <Disclosure summary={`Filters: ${filtersSummary}`}>
          <div className="grid grid-cols-1 gap-4 sm:grid-cols-3">
            <Field label="Period">
              {(c) => (
                <Select
                  {...c}
                  value={period}
                  onValueChange={(next) => setPeriod(next as Period)}
                  options={PERIODS.map((p) => ({ value: p.value, label: p.label }))}
                />
              )}
            </Field>
            <Field label="Warehouse">
              {(c) => (
                <Select
                  {...c}
                  value={warehouse}
                  onValueChange={setWarehouse}
                  options={warehouseOptions}
                />
              )}
            </Field>
            <Field label="Item">
              {(c) => (
                <EntityPicker<ItemChoice>
                  {...c}
                  value={item}
                  onChange={setItem}
                  search={searchItemChoices}
                  placeholder="All items"
                  searchPlaceholder="Search by name or SKU"
                  emptyText="No items match"
                  clearable
                />
              )}
            </Field>
          </div>
        </Disclosure>

        <ChoiceTiles<Report>
          layout="bar"
          label="Turnaround reports"
          value={report}
          onChange={setReport}
          options={REPORTS}
        />

        <section
          aria-label={REPORTS.find((r) => r.value === report)?.label}
          className="flex flex-col gap-4"
        >
          {report === "reorder" ? (
            <ReorderList
              data={suggestions.data}
              loading={suggestions.isPending}
              error={suggestions.error}
              onRetry={() => void suggestions.refetch()}
            />
          ) : null}

          {report === "turns" ? (
            <>
              {f ? <p className="m-0 text-sm text-text-2">{`${f.from} to ${f.to}`}</p> : null}
              {figures.isPending ? (
                <div role="status" aria-label="Loading stock turns" className="flex flex-col gap-2">
                  <Skeleton className="h-6 w-full" />
                  <Skeleton className="h-6 w-full" />
                </div>
              ) : figures.error ? (
                <InlineError
                  message={`Stock turns could not be loaded. ${queryError(figures.error)}`}
                  action={
                    <Button size="compact" onClick={() => void figures.refetch()}>
                      Try again
                    </Button>
                  }
                />
              ) : f ? (
                <dl className="m-0 grid grid-cols-1 gap-4 sm:grid-cols-2 lg:grid-cols-4">
                  <Measure
                    icon="refresh"
                    label="Stock turns"
                    value={turnsText(f.turns)}
                    muted={f.turns === null}
                  />
                  <Measure
                    icon="calendar"
                    label="Days on hand"
                    value={daysOnHandText(f.days_on_hand)}
                    muted={f.days_on_hand === null}
                  />
                  <Measure
                    icon="money-out"
                    label="Cost of goods sold"
                    value={formatAmount(f.cogs, base)}
                  />
                  <Measure
                    icon="inventory"
                    label="Average stock value"
                    value={formatAmount(f.average_value, base)}
                  />
                </dl>
              ) : null}
            </>
          ) : null}

          {report === "orders" ? (
            <CycleSection
              label="Order to delivery"
              data={orderCycle.data}
              loading={orderCycle.isPending}
              error={orderCycle.error}
              onRetry={() => void orderCycle.refetch()}
              withLead={false}
              emptyMessage="No completed sales lines."
            />
          ) : null}

          {report === "purchases" ? (
            <CycleSection
              label="Purchase order to receipt"
              data={poCycle.data}
              loading={poCycle.isPending}
              error={poCycle.error}
              onRetry={() => void poCycle.refetch()}
              withLead
              emptyMessage="No completed purchase lines."
            />
          ) : null}

          {report === "age" ? (
            <AgingSection
              data={aging.data}
              loading={aging.isPending}
              error={aging.error}
              onRetry={() => void aging.refetch()}
            />
          ) : null}
        </section>
      </div>
    </div>
  );
}
