//! Turnaround: what to reorder, how fast stock turns, how old it is, and how long
//! orders and purchases take. Every figure is computed from the stock movements
//! and the order records, never from journal balances, and one that cannot be
//! stated reads "Not enough activity" instead of zero. Nothing here shows an id.

import { useMemo, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { PageHeader } from "@finops/ui";
import { Button, EntityPicker, Field, InlineError, Select, Skeleton } from "@finops/ui/primitives";

import { displayMoney } from "../../lib/finance";
import { stale } from "../../lib/query";
import { navigate } from "../../lib/router";
import { queryError } from "../../lib/ui-hooks";
import { AgingSection } from "./AgingSection";
import { CycleSection } from "./CycleSection";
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
import {
  PERIODS,
  daysOnHandText,
  periodRange,
  turnsText,
  NOT_ENOUGH_ACTIVITY,
  type Period,
} from "./turnaroundModel";
import { useWarehouseNames } from "./warehouses";

export const TURNAROUND_PATH = "/app/tools/inventory/turnaround";

const ALL = "__all__";

function Section({
  id,
  title,
  description,
  children,
}: {
  id: string;
  title: string;
  description?: string;
  children: React.ReactNode;
}): React.JSX.Element {
  return (
    <section aria-labelledby={id} className="flex flex-col gap-4">
      <div className="flex flex-col gap-1">
        <h2 id={id} className="m-0 text-xl font-semibold text-text">
          {title}
        </h2>
        {description ? <p className="m-0 text-sm text-text-2">{description}</p> : null}
      </div>
      {children}
    </section>
  );
}

function Measure({
  label,
  value,
  muted,
}: {
  label: string;
  value: string;
  muted?: boolean;
}): React.JSX.Element {
  return (
    <div className="flex flex-col gap-1">
      <dt className="text-sm text-text-2">{label}</dt>
      <dd
        className={`m-0 text-xl font-semibold tabular-nums ${muted ? "text-text-2" : "text-text"}`}
      >
        {value}
      </dd>
    </div>
  );
}

export function TurnaroundPage(): React.JSX.Element {
  const [today] = useState(() => new Date());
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

  return (
    <div className="lm-page">
      <PageHeader
        title="Turnaround"
        subtitle="What to reorder, how fast stock sells, how old it is and how long orders take."
        actions={
          <Button variant="ghost" onClick={() => navigate("/app/tools/inventory")}>
            Inventory
          </Button>
        }
      />
      <div className="mt-4 flex max-w-app flex-col gap-12 px-2">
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

        <Section
          id="reorder-heading"
          title="Needs reordering"
          description="Items whose projected available quantity (on hand, less reserved, plus on order, less promised to customers) is at or below the reorder point."
        >
          <ReorderList
            data={suggestions.data}
            loading={suggestions.isPending}
            error={suggestions.error}
            onRetry={() => void suggestions.refetch()}
          />
        </Section>

        <Section
          id="turns-heading"
          title="Stock turns"
          description={
            f
              ? `From ${f.from} to ${f.to}, ${f.days} ${f.days === 1 ? "day" : "days"}. Cost of goods sold over the average of the stock value at the start and the end.`
              : undefined
          }
        >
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
            <>
              <dl className="m-0 grid grid-cols-1 gap-4 sm:grid-cols-2 lg:grid-cols-4">
                <Measure label="Stock turns" value={turnsText(f.turns)} muted={f.turns === null} />
                <Measure
                  label="Days on hand"
                  value={daysOnHandText(f.days_on_hand)}
                  muted={f.days_on_hand === null}
                />
                <Measure label="Cost of goods sold" value={displayMoney(f.cogs)} />
                <Measure label="Average stock value" value={displayMoney(f.average_value)} />
              </dl>
              {f.status === "not_enough_activity" ? (
                <p className="m-0 text-sm text-text-2">
                  {NOT_ENOUGH_ACTIVITY}: nothing was sold from stock in this range, or no stock was
                  held, so turns cannot be stated.
                </p>
              ) : null}
            </>
          ) : null}
        </Section>

        <Section
          id="order-cycle-heading"
          title="Order to delivery"
          description="Days from the sales order to the delivery that completed each line."
        >
          <CycleSection
            label="Order to delivery"
            data={orderCycle.data}
            loading={orderCycle.isPending}
            error={orderCycle.error}
            onRetry={() => void orderCycle.refetch()}
            withLead={false}
            emptyMessage="No sales order line was completed in this range."
          />
        </Section>

        <Section
          id="po-cycle-heading"
          title="Purchase order to receipt"
          description="Days from approval of the purchase order to the receipt that completed each line, next to the lead time you declared."
        >
          <CycleSection
            label="Purchase order to receipt"
            data={poCycle.data}
            loading={poCycle.isPending}
            error={poCycle.error}
            onRetry={() => void poCycle.refetch()}
            withLead
            emptyMessage="No purchase order line was completed in this range."
          />
        </Section>

        <Section
          id="aging-heading"
          title="Stock by age"
          description="Stock on hand today, newest receipts first."
        >
          <AgingSection
            data={aging.data}
            loading={aging.isPending}
            error={aging.error}
            onRetry={() => void aging.refetch()}
          />
        </Section>
      </div>
    </div>
  );
}
