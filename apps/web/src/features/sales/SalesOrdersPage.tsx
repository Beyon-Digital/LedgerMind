//! Sales: the orders taken from customers, filtered by status and customer. An
//! order row shows its customer, status, how much has been delivered and its
//! total. Below the page's own width each row stacks into one block. Nothing here
//! shows an id.

import { useState } from "react";
import { useInfiniteQuery } from "@tanstack/react-query";
import { Plus } from "@finops/ui/icons";
import { PageHeader } from "@finops/ui";
import {
  Button,
  Disclosure,
  EmptyState,
  EntityPicker,
  Field,
  IconChip,
  InlineError,
  Select,
  Skeleton,
  type PickerItem,
} from "@finops/ui/primitives";

import { HeaderAction } from "../../app/HeaderAction";
import { stale } from "../../lib/query";
import { Link, navigate } from "../../lib/router";
import { queryError } from "../../lib/ui-hooks";
import { partyInitials } from "../contacts/partyModel";
import { fmtDate } from "../workbench/helpers";
import { useNewParam } from "../../lib/new-param";
import { SalesOrderDialog } from "./SalesOrderDialog";
import { StatusBadge } from "./SalesParts";
import {
  listSalesOrders,
  salesKeys,
  searchCustomers,
  type SalesLifecycle,
  type SalesOrderRow,
} from "./salesApi";
import { LIFECYCLE_ORDER, deliveryProgress, lifecycleView } from "./salesModel";
import { salesOrderPath } from "./salesPaths";
import { formatAmount } from "@finops/api-client";

const ALL = "ALL";
const PAGE_SIZE = 50;

const STATUS_OPTIONS = [
  { value: ALL, label: "All statuses" },
  ...LIFECYCLE_ORDER.map((lifecycle) => ({
    value: lifecycle,
    label: lifecycleView(lifecycle).label,
  })),
];

const plural = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`;

function OrderRow({ order }: { order: SalesOrderRow }): React.JSX.Element {
  const customer = order.customer_name ?? "Customer";
  return (
    <li className="border-b border-border">
      <Link
        href={salesOrderPath(order.sales_order_id)}
        className="grid grid-cols-1 gap-2 py-3 text-text no-underline hover:bg-surface-2 @3xl:grid-cols-12 @3xl:items-center @3xl:gap-3 @3xl:px-2"
      >
        <div className="flex min-w-0 items-center gap-3 @3xl:col-span-3">
          <IconChip initials={partyInitials(customer)} size="sm" />
          <div className="flex min-w-0 flex-col gap-1">
            <span className="text-sm font-medium text-text">{customer}</span>
            <span className="text-xs text-text-3">
              {[
                order.order_number ?? "Not numbered yet",
                order.order_ref,
                fmtDate(order.order_date),
                plural(order.line_count, "line", "lines"),
              ]
                .filter(Boolean)
                .join(" · ")}
            </span>
          </div>
        </div>
        <div className="@3xl:col-span-3">
          <StatusBadge lifecycle={order.lifecycle} />
        </div>
        <div className="text-sm text-text-2 @3xl:col-span-3">{deliveryProgress(order)}</div>
        <div className="text-sm text-text @3xl:col-span-3 @3xl:text-right">
          <span className="font-medium whitespace-nowrap tabular-nums">
            {formatAmount(order.ordered_total, order.currency)}
          </span>
        </div>
      </Link>
    </li>
  );
}

/** What the list needs of the paged query. */
interface OrdersState {
  isPending: boolean;
  error: Error | null;
  hasNextPage: boolean;
  isFetchingNextPage: boolean;
  refetch: () => unknown;
  fetchNextPage: () => unknown;
}

function OrdersList({
  query,
  rows,
  filtered,
  onClearFilters,
  onNew,
}: {
  query: OrdersState;
  rows: SalesOrderRow[];
  filtered: boolean;
  onClearFilters: () => void;
  onNew: () => void;
}): React.JSX.Element {
  if (query.isPending) {
    return (
      <div role="status" aria-label="Loading orders" className="flex flex-col gap-2">
        <Skeleton className="h-11 w-full" />
        <Skeleton className="h-11 w-full" />
        <Skeleton className="h-11 w-full" />
      </div>
    );
  }
  if (query.error) {
    return (
      <InlineError
        message={queryError(query.error)}
        action={
          <Button size="compact" onClick={() => void query.refetch()}>
            Try again
          </Button>
        }
      />
    );
  }
  if (rows.length === 0) {
    return filtered ? (
      <EmptyState
        icon="filter"
        message="No orders match these filters."
        action={
          <Button variant="secondary" onClick={onClearFilters}>
            Clear filters
          </Button>
        }
      />
    ) : (
      <EmptyState
        icon="document"
        message="No sales orders yet."
        action={
          <Button variant="primary" onClick={onNew}>
            <Plus aria-hidden="true" />
            New sales order
          </Button>
        }
      />
    );
  }
  return (
    <div className="@container flex flex-col">
      <div
        aria-hidden="true"
        className="hidden grid-cols-12 gap-3 border-b border-border px-2 pb-2 text-xs text-text-3 @3xl:grid"
      >
        <span className="col-span-3">Customer</span>
        <span className="col-span-3">Status</span>
        <span className="col-span-3">Delivered</span>
        <span className="col-span-3 text-right">Total</span>
      </div>
      <ul aria-label="Sales orders" className="m-0 flex list-none flex-col p-0">
        {rows.map((order) => (
          <OrderRow key={order.sales_order_id} order={order} />
        ))}
      </ul>
      {query.hasNextPage ? (
        <div className="pt-3">
          <Button
            variant="secondary"
            disabled={query.isFetchingNextPage}
            onClick={() => void query.fetchNextPage()}
          >
            {query.isFetchingNextPage ? "Loading…" : "Show more orders"}
          </Button>
        </div>
      ) : null}
    </div>
  );
}

export function SalesOrdersPage(): React.JSX.Element {
  const [creating, setCreating] = useState(false);
  useNewParam(() => setCreating(true));
  const [status, setStatus] = useState<string>(ALL);
  const [customer, setCustomer] = useState<PickerItem | null>(null);
  const lifecycle = status === ALL ? undefined : (status as SalesLifecycle);
  const orders = useInfiniteQuery({
    queryKey: salesKeys.orders({ lifecycle: status, customerId: customer?.id ?? "" }),
    staleTime: stale.accounts,
    initialPageParam: undefined as string | undefined,
    queryFn: ({ signal, pageParam }) =>
      listSalesOrders(
        { lifecycle, party_id: customer?.id, limit: PAGE_SIZE, cursor: pageParam },
        { signal },
      ),
    getNextPageParam: (last) => last.next_cursor ?? undefined,
  });
  const rows = orders.data?.pages.flatMap((page) => page.items) ?? [];
  const filtered = status !== ALL || customer !== null;
  // With no orders at all, the empty state carries the one primary action.
  const knownEmpty = orders.isSuccess && rows.length === 0 && !filtered;
  // Nothing to narrow until there is something listed.
  const showFilters = filtered || rows.length > 0;
  const filtersSummary = [
    "Filters",
    [
      status === ALL ? "" : (STATUS_OPTIONS.find((option) => option.value === status)?.label ?? ""),
      customer?.label ?? "",
    ]
      .filter(Boolean)
      .join(", "),
  ]
    .filter(Boolean)
    .join(": ");

  return (
    <div className="lm-page">
      <PageHeader
        title="Sales orders"
        actions={
          knownEmpty ? null : (
            <HeaderAction
              icon={Plus}
              label="New sales order"
              primary
              onClick={() => setCreating(true)}
            />
          )
        }
      />
      <div className="mt-4 flex max-w-app flex-col gap-6 px-2">
        {showFilters ? (
          <Disclosure summary={filtersSummary}>
            <div className="grid grid-cols-1 gap-4 sm:grid-cols-2">
              <Field label="Status">
                {(c) => (
                  <Select
                    {...c}
                    value={status}
                    onValueChange={setStatus}
                    options={STATUS_OPTIONS}
                  />
                )}
              </Field>
              <Field label="Customer">
                {(c) => (
                  <EntityPicker<PickerItem>
                    {...c}
                    value={customer}
                    onChange={setCustomer}
                    search={(query, signal) => searchCustomers(query, { signal })}
                    placeholder="All customers"
                    searchPlaceholder="Search customers"
                    emptyText="No customers found"
                    clearable
                  />
                )}
              </Field>
            </div>
          </Disclosure>
        ) : null}
        <OrdersList
          query={orders}
          rows={rows}
          filtered={filtered}
          onClearFilters={() => {
            setStatus(ALL);
            setCustomer(null);
          }}
          onNew={() => setCreating(true)}
        />
      </div>
      {creating ? (
        <SalesOrderDialog
          open
          onOpenChange={(open) => !open && setCreating(false)}
          onSaved={(orderId) => navigate(salesOrderPath(orderId))}
        />
      ) : null}
    </div>
  );
}
