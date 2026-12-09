//! Purchases: the orders placed with vendors, filtered by status and vendor, and
//! the purchase requests that come before them (the Requests tab). An order row
//! shows its vendor, status, how much has arrived and been billed, and its
//! total. Below 768px each row stacks into one block. Nothing here shows an id.

import { useState } from "react";
import { useInfiniteQuery } from "@tanstack/react-query";
import { Plus } from "@finops/ui/icons";
import { PageHeader } from "@finops/ui";
import {
  Button,
  ChoiceTiles,
  Disclosure,
  EmptyState,
  EntityPicker,
  Field,
  IconChip,
  InlineError,
  Select,
  Skeleton,
  type ChoiceOption,
  type PickerItem,
} from "@finops/ui/primitives";

import { HeaderAction } from "../../app/HeaderAction";
import { stale } from "../../lib/query";
import { Link, navigate } from "../../lib/router";
import { queryError } from "../../lib/ui-hooks";
import { partyInitials } from "../contacts/partyModel";
import { searchVendors } from "../money-out/billEntry";
import { fmtDate } from "../workbench/helpers";
import { LIFECYCLE_ORDER, billingProgress, lifecycleView, receiptProgress } from "./orderModel";
import { useNewParam } from "../../lib/new-param";
import { PurchaseOrderDialog } from "./PurchaseOrderDialog";
import { StatusBadge } from "./PurchaseParts";
import { orderPath } from "./purchasePaths";
import { RequisitionsPanel } from "./RequisitionsPanel";
import {
  listPurchaseOrders,
  purchaseKeys,
  type PoLifecycle,
  type PurchaseOrderRow,
} from "./purchasesApi";
import { formatAmount } from "@finops/api-client";

type Tab = "orders" | "requests";

const VIEWS: ReadonlyArray<ChoiceOption<Tab>> = [
  { value: "orders", label: "Orders", icon: "procurement" },
  { value: "requests", label: "Requests", icon: "message" },
];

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

function OrderRow({ order }: { order: PurchaseOrderRow }): React.JSX.Element {
  const vendor = order.vendor_name ?? "Vendor";
  return (
    <li className="border-b border-border">
      <Link
        href={orderPath(order.po_id)}
        className="grid grid-cols-1 gap-2 py-3 text-text no-underline hover:bg-surface-2 @3xl:grid-cols-12 @3xl:items-center @3xl:gap-3 @3xl:px-2"
      >
        <div className="flex min-w-0 items-center gap-3 @3xl:col-span-3">
          <IconChip initials={partyInitials(vendor)} size="sm" />
          <div className="flex min-w-0 flex-col gap-1">
            <span className="text-sm font-medium text-text">{vendor}</span>
            <span className="text-xs text-text-3">
              {[order.po_ref, fmtDate(order.created_at), plural(order.line_count, "line", "lines")]
                .filter(Boolean)
                .join(" · ")}
            </span>
          </div>
        </div>
        <div className="@3xl:col-span-3">
          <StatusBadge lifecycle={order.lifecycle} />
        </div>
        <div className="flex flex-col gap-1 @3xl:col-span-3">
          <span className="text-sm text-text-2">{receiptProgress(order)}</span>
          <span className="text-xs text-text-3">{billingProgress(order.billing_state)}</span>
        </div>
        <div className="text-sm text-text @3xl:col-span-3 @3xl:text-right">
          <span className="font-medium whitespace-nowrap tabular-nums">
            {formatAmount(order.committed_total, order.currency)}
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

interface OrdersProps {
  query: OrdersState;
  rows: PurchaseOrderRow[];
  filtered: boolean;
  onClearFilters: () => void;
  onNew: () => void;
}

function OrdersList({
  query,
  rows,
  filtered,
  onClearFilters,
  onNew,
}: OrdersProps): React.JSX.Element {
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
        icon="procurement"
        message="No purchase orders yet."
        action={
          <Button variant="primary" onClick={onNew}>
            <Plus aria-hidden="true" />
            New purchase order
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
        <span className="col-span-3">Vendor</span>
        <span className="col-span-3">Status</span>
        <span className="col-span-3">Received and billed</span>
        <span className="col-span-3 text-right">Total</span>
      </div>
      <ul aria-label="Purchase orders" className="m-0 flex list-none flex-col p-0">
        {rows.map((order) => (
          <OrderRow key={order.po_id} order={order} />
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

export function PurchasesPage(): React.JSX.Element {
  const [tab, setTab] = useState<Tab>("orders");
  const [creating, setCreating] = useState(false);
  useNewParam(() => {
    setTab("orders");
    setCreating(true);
  });
  const [status, setStatus] = useState<string>(ALL);
  const [vendor, setVendor] = useState<PickerItem | null>(null);
  const lifecycle = status === ALL ? undefined : (status as PoLifecycle);
  const orders = useInfiniteQuery({
    queryKey: purchaseKeys.orders({ lifecycle: status, vendorId: vendor?.id ?? "" }),
    staleTime: stale.accounts,
    enabled: tab === "orders",
    initialPageParam: undefined as string | undefined,
    queryFn: ({ signal, pageParam }) =>
      listPurchaseOrders(
        { lifecycle, party_id: vendor?.id, limit: PAGE_SIZE, cursor: pageParam },
        { signal },
      ),
    getNextPageParam: (last) => last.next_cursor ?? undefined,
  });
  const rows = orders.data?.pages.flatMap((page) => page.items) ?? [];
  const filtered = status !== ALL || vendor !== null;
  // With no orders at all, the empty state carries the one primary action.
  const knownEmpty = orders.isSuccess && rows.length === 0 && !filtered;
  // Nothing to narrow until there is something listed.
  const showFilters = filtered || rows.length > 0;
  const filtersSummary = [
    "Filters",
    [
      status === ALL ? "" : (STATUS_OPTIONS.find((option) => option.value === status)?.label ?? ""),
      vendor?.label ?? "",
    ]
      .filter(Boolean)
      .join(", "),
  ]
    .filter(Boolean)
    .join(": ");

  return (
    <div className="lm-page">
      <PageHeader
        title="Purchase orders"
        actions={
          tab === "orders" && !knownEmpty ? (
            <HeaderAction
              icon={Plus}
              label="New purchase order"
              primary
              onClick={() => setCreating(true)}
            />
          ) : null
        }
      />
      <div className="mt-4 flex max-w-app flex-col gap-6 px-2">
        <ChoiceTiles<Tab>
          layout="bar"
          label="Purchases"
          value={tab}
          onChange={setTab}
          options={VIEWS}
        />
        {tab === "orders" ? (
          <div>
            {showFilters ? (
              <Disclosure summary={filtersSummary} className="mb-4">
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
                  <Field label="Vendor">
                    {(c) => (
                      <EntityPicker<PickerItem>
                        {...c}
                        value={vendor}
                        onChange={setVendor}
                        search={(query, signal) => searchVendors(query, { signal })}
                        placeholder="All vendors"
                        searchPlaceholder="Search vendors"
                        emptyText="No vendors found"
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
                setVendor(null);
              }}
              onNew={() => setCreating(true)}
            />
          </div>
        ) : (
          <RequisitionsPanel />
        )}
      </div>
      {creating ? (
        <PurchaseOrderDialog
          open
          onOpenChange={(open) => !open && setCreating(false)}
          onCreated={(poId) => navigate(orderPath(poId))}
        />
      ) : null}
    </div>
  );
}
