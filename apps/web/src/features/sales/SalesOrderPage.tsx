//! One sales order: who it is for and where it stands, its lines with ordered,
//! delivered, returned, invoiced and cancelled quantities, and the deliveries and
//! returns recorded against it. Below the page's own width each line becomes one
//! block (the description, then a label and value for each quantity) so nothing
//! scrolls sideways. Nothing here shows an id.

import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { PageHeader } from "@finops/ui";
import { Button, EmptyState, InlineError, Skeleton } from "@finops/ui/primitives";

import { displayMoney } from "../../lib/finance";
import { stale } from "../../lib/query";
import { Link, navigate } from "../../lib/router";
import { queryError } from "../../lib/ui-hooks";
import { MovementNotice } from "../inventory/MovementParts";
import { priceText } from "../purchases/orderModel";
import { fmtDate } from "../workbench/helpers";
import { DeliveryDialog } from "./DeliveryDialog";
import { DeliveryList } from "./DeliveryParts";
import { DeliveryReturnDialog } from "./DeliveryReturnDialog";
import {
  CancelOrderDialog,
  CloseOrderDialog,
  useConfirmOrder,
  useDraftInvoice,
} from "./OrderActions";
import { SalesOrderDialog } from "./SalesOrderDialog";
import { StatusBadge } from "./SalesParts";
import {
  getSalesOrder,
  listDeliveries,
  salesKeys,
  type DeliveryRow,
  type SalesLineRow,
  type SalesOrderDetail,
} from "./salesApi";
import { canReturn, deliveryProgress, lifecycleView, orderActions, withUnit } from "./salesModel";
import { SALES_PATH, invoicePath } from "./salesPaths";
import { formatQty, parseDec } from "../inventory/decimal";

function SectionError({
  message,
  onRetry,
}: {
  message: string;
  onRetry: () => void;
}): React.JSX.Element {
  return (
    <InlineError
      message={message}
      action={
        <Button size="compact" onClick={onRetry}>
          Try again
        </Button>
      }
    />
  );
}

function SectionSkeleton({ label }: { label: string }): React.JSX.Element {
  return (
    <div role="status" aria-label={label} className="flex flex-col gap-2">
      <Skeleton className="h-11 w-full" />
      <Skeleton className="h-11 w-full" />
    </div>
  );
}

/** One quantity of a line: a label that reads on the stacked layout and is
 * announced (not shown) under the column headers, and a right-aligned number. */
function Quantity({ label, value }: { label: string; value: string }): React.JSX.Element {
  return (
    <div className="flex items-baseline justify-between gap-3 @3xl:col-span-1 @3xl:justify-end">
      <span className="text-xs text-text-3 @3xl:sr-only">{label}</span>
      <span className="text-sm tabular-nums text-text wrap-anywhere">{value}</span>
    </div>
  );
}

/** The unit price with every digit, and the discount when the line has one. */
function unitPriceText(line: SalesLineRow): string {
  const discount = parseDec(line.discount_percent, 12);
  const price = priceText(line.unit_price);
  return discount && discount.units > 0n ? `${price} less ${formatQty(discount)}%` : price;
}

const COLUMN_HEADS = ["Ordered", "Delivered", "Returned", "Invoiced", "Cancelled"] as const;

/** What a line says under its description: the unit, whether it comes from stock
 * and what is still held back for it. */
function lineDetail(line: SalesLineRow): string {
  const reserved = parseDec(line.reserved_qty, 12);
  const held =
    reserved && reserved.units > 0n && line.reservation_state === "ACTIVE"
      ? `${withUnit(reserved, line.uom_code)} reserved`
      : null;
  return [line.uom_code, line.stock_linked ? "Tracked in stock" : null, held]
    .filter(Boolean)
    .join(" · ");
}

function Lines({
  lines,
  total,
  currency,
}: {
  lines: SalesLineRow[];
  total: string;
  currency: string;
}) {
  return (
    <div className="@container flex flex-col">
      <div
        aria-hidden="true"
        className="hidden grid-cols-12 gap-3 border-b border-border pb-2 text-xs text-text-3 @3xl:grid"
      >
        <span className="col-span-3">Description</span>
        {COLUMN_HEADS.map((head) => (
          <span key={head} className="col-span-1 text-right">
            {head}
          </span>
        ))}
        <span className="col-span-2 text-right">Unit price</span>
        <span className="col-span-2 text-right">Amount</span>
      </div>
      <ul aria-label="Order lines" className="m-0 flex list-none flex-col p-0">
        {lines.map((line) => (
          <li
            key={line.sales_line_id}
            className="grid grid-cols-1 gap-2 border-b border-border py-3 @3xl:grid-cols-12 @3xl:items-baseline @3xl:gap-3"
          >
            <div className="flex min-w-0 flex-col gap-1 @3xl:col-span-3">
              <span className="text-sm font-medium text-text">{line.description}</span>
              <span className="text-xs text-text-3">{lineDetail(line)}</span>
            </div>
            <Quantity label="Ordered" value={line.ordered_qty} />
            <Quantity label="Delivered" value={line.delivered_qty} />
            <Quantity label="Returned" value={line.returned_qty} />
            <Quantity label="Invoiced" value={line.invoiced_qty} />
            <Quantity label="Cancelled" value={line.cancelled_qty} />
            <div className="flex items-baseline justify-between gap-3 @3xl:col-span-2 @3xl:justify-end">
              <span className="text-xs text-text-3 @3xl:sr-only">Unit price</span>
              <span className="text-sm tabular-nums text-text">{unitPriceText(line)}</span>
            </div>
            <div className="flex items-baseline justify-between gap-3 @3xl:col-span-2 @3xl:justify-end">
              <span className="text-xs text-text-3 @3xl:sr-only">Amount</span>
              <span className="text-sm font-medium tabular-nums text-text">
                {displayMoney(line.extended_amount)}
              </span>
            </div>
          </li>
        ))}
      </ul>
      <p className="m-0 flex items-baseline justify-between gap-3 py-3 text-sm text-text-2 @3xl:justify-end">
        <span>Order total</span>
        <span className="text-base font-semibold tabular-nums text-text">
          {displayMoney(total)} {currency}
        </span>
      </p>
    </div>
  );
}

export function SalesOrderPage({ id }: { id: string }): React.JSX.Element {
  const order = useQuery({
    queryKey: salesKeys.order(id),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => getSalesOrder(id, { signal }),
  });
  const back = (
    <Button variant="ghost" onClick={() => navigate(SALES_PATH)}>
      All orders
    </Button>
  );

  if (order.isPending) {
    return (
      <div className="lm-page">
        <PageHeader title="Sales order" actions={back} />
        <div className="mt-4 max-w-app px-2">
          <SectionSkeleton label="Loading the order" />
        </div>
      </div>
    );
  }
  if (order.error) {
    return (
      <div className="lm-page">
        <PageHeader title="Sales order" actions={back} />
        <div className="mt-4 px-2">
          <SectionError message={queryError(order.error)} onRetry={() => void order.refetch()} />
        </div>
      </div>
    );
  }
  if (!order.data) {
    return (
      <div className="lm-page">
        <PageHeader title="Sales order" actions={back} />
        <div className="mt-4 px-2">
          <EmptyState
            message="This order could not be found. It may belong to another workspace."
            action={
              <Button variant="primary" onClick={() => navigate(SALES_PATH)}>
                Go to sales
              </Button>
            }
          />
        </div>
      </div>
    );
  }
  return <OrderView po={order.data} back={back} />;
}

function OrderView({
  po,
  back,
}: {
  po: SalesOrderDetail;
  back: React.JSX.Element;
}): React.JSX.Element {
  const id = po.sales_order_id;
  const deliveries = useQuery({
    queryKey: salesKeys.deliveries(id),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listDeliveries({ sales_order_id: id }, { signal }),
  });
  const [notice, setNotice] = useState<string | null>(null);
  const [editing, setEditing] = useState(false);
  const [delivering, setDelivering] = useState(false);
  const [cancelling, setCancelling] = useState(false);
  const [closing, setClosing] = useState(false);
  const [returning, setReturning] = useState<DeliveryRow | null>(null);
  const confirm = useConfirmOrder(po, setNotice);
  const invoice = useDraftInvoice(id, (headerId) => navigate(invoicePath(headerId)));

  const view = lifecycleView(po.lifecycle);
  const lines = po.lines;
  const actions = orderActions(po.lifecycle, lines);
  const customer = po.customer_name ?? "Customer";
  const title = po.order_number
    ? `Order ${po.order_number}`
    : po.order_ref
      ? `Draft order ${po.order_ref}`
      : `Draft order for ${customer}`;
  const busy = confirm.pending || invoice.pending;
  const actionError = confirm.error ?? invoice.error;
  // One primary action: the next step of the order, in the order they come.
  const primary = actions.confirm
    ? "confirm"
    : actions.deliver
      ? "deliver"
      : actions.invoice
        ? "invoice"
        : null;
  const anyAction =
    actions.confirm ||
    actions.edit ||
    actions.deliver ||
    actions.invoice ||
    actions.cancel ||
    actions.close !== null;

  return (
    <div className="lm-page">
      <PageHeader
        title={title}
        subtitle={`Sales order · created ${fmtDate(po.created_at)}`}
        actions={back}
      />
      <div className="mt-4 flex max-w-app flex-col gap-8 px-2">
        <section aria-label="Order summary" className="flex flex-col gap-4">
          <dl className="m-0 grid grid-cols-1 gap-4 sm:grid-cols-2">
            <div className="flex flex-col gap-1">
              <dt className="text-xs text-text-3">Customer</dt>
              <dd className="m-0 text-sm text-text">
                {po.customer_name ? (
                  // The legacy link colour is violet and outranks utilities, so the
                  // accent comes from the parent, which the link inherits from.
                  <span className="text-accent">
                    <Link
                      href={`/app/tools/customers/${encodeURIComponent(po.party_id)}`}
                      data-slot="link"
                      className="hover:underline"
                    >
                      {po.customer_name}
                    </Link>
                  </span>
                ) : (
                  customer
                )}
              </dd>
            </div>
            <div className="flex flex-col gap-1">
              <dt className="text-xs text-text-3">Status</dt>
              <dd className="m-0">
                <StatusBadge lifecycle={po.lifecycle} />
              </dd>
            </div>
            <div className="flex flex-col gap-1">
              <dt className="text-xs text-text-3">Total</dt>
              <dd className="m-0 text-sm text-text">
                <span className="tabular-nums">{displayMoney(po.ordered_total)}</span> {po.currency}
              </dd>
            </div>
            <div className="flex flex-col gap-1">
              <dt className="text-xs text-text-3">Delivery</dt>
              <dd className="m-0 text-sm text-text">{deliveryProgress(po)}</dd>
            </div>
            <div className="flex flex-col gap-1">
              <dt className="text-xs text-text-3">Order date</dt>
              <dd className="m-0 text-sm text-text">{fmtDate(po.order_date)}</dd>
            </div>
            {po.requested_date ? (
              <div className="flex flex-col gap-1">
                <dt className="text-xs text-text-3">Delivery wanted by</dt>
                <dd className="m-0 text-sm text-text">{fmtDate(po.requested_date)}</dd>
              </div>
            ) : null}
            {po.order_ref ? (
              <div className="flex flex-col gap-1">
                <dt className="text-xs text-text-3">Customer's reference</dt>
                <dd className="m-0 text-sm text-text">{po.order_ref}</dd>
              </div>
            ) : null}
            {po.warehouse_name ? (
              <div className="flex flex-col gap-1">
                <dt className="text-xs text-text-3">Warehouse</dt>
                <dd className="m-0 text-sm text-text">
                  {po.warehouse_name}
                  {po.reserve_stock ? " · stock is reserved here" : ""}
                </dd>
              </div>
            ) : null}
          </dl>
          {po.memo ? <p className="m-0 max-w-prose-spec text-sm text-text-2">{po.memo}</p> : null}
          <p className="m-0 max-w-prose-spec text-sm text-text-2">{view.summary}</p>
          {notice ? <MovementNotice message={notice} onDismiss={() => setNotice(null)} /> : null}
          {anyAction ? (
            <div className="flex flex-wrap items-center gap-2">
              {actions.confirm ? (
                <Button
                  variant={primary === "confirm" ? "primary" : "secondary"}
                  disabled={busy}
                  onClick={confirm.start}
                >
                  {confirm.pending ? "Confirming…" : "Confirm order"}
                </Button>
              ) : null}
              {actions.deliver ? (
                <Button
                  variant={primary === "deliver" ? "primary" : "secondary"}
                  disabled={busy}
                  onClick={() => setDelivering(true)}
                >
                  Deliver goods
                </Button>
              ) : null}
              {actions.invoice ? (
                <Button
                  variant={primary === "invoice" ? "primary" : "secondary"}
                  disabled={busy}
                  onClick={invoice.start}
                >
                  {invoice.pending ? "Drafting…" : "Draft invoice"}
                </Button>
              ) : null}
              {actions.edit ? (
                <Button variant="secondary" disabled={busy} onClick={() => setEditing(true)}>
                  Edit order
                </Button>
              ) : null}
              {actions.close ? (
                <Button variant="destructive" disabled={busy} onClick={() => setClosing(true)}>
                  {actions.close}
                </Button>
              ) : null}
              {actions.cancel ? (
                <Button variant="destructive" disabled={busy} onClick={() => setCancelling(true)}>
                  Cancel order
                </Button>
              ) : null}
            </div>
          ) : null}
          {actionError ? <InlineError message={actionError} /> : null}
        </section>

        <section aria-labelledby="so-lines" className="flex flex-col gap-3">
          <h2 id="so-lines" className="m-0 text-xl font-semibold text-text">
            Lines
          </h2>
          {lines.length === 0 ? (
            <EmptyState message="This order has no lines." />
          ) : (
            <Lines lines={lines} total={po.ordered_total} currency={po.currency} />
          )}
        </section>

        <section aria-labelledby="so-deliveries" className="flex flex-col gap-3">
          <h2 id="so-deliveries" className="m-0 text-xl font-semibold text-text">
            Deliveries and returns
          </h2>
          {deliveries.isPending ? (
            <SectionSkeleton label="Loading the deliveries" />
          ) : deliveries.error ? (
            <SectionError
              message={queryError(deliveries.error)}
              onRetry={() => void deliveries.refetch()}
            />
          ) : (deliveries.data ?? []).length === 0 ? (
            <EmptyState message="Nothing has been delivered against this order yet." />
          ) : (
            <DeliveryList
              deliveries={deliveries.data ?? []}
              returnable={canReturn(po.lifecycle)}
              onReturn={setReturning}
            />
          )}
        </section>
      </div>
      {editing ? (
        <SalesOrderDialog
          open
          draft={po}
          onOpenChange={(open) => !open && setEditing(false)}
          onSaved={() => setNotice("The draft was saved.")}
        />
      ) : null}
      {delivering ? (
        <DeliveryDialog
          order={po}
          lines={lines}
          onOpenChange={(open) => !open && setDelivering(false)}
          onDone={setNotice}
        />
      ) : null}
      {returning ? (
        <DeliveryReturnDialog
          delivery={returning}
          onOpenChange={(open) => !open && setReturning(null)}
          onDone={setNotice}
        />
      ) : null}
      {cancelling ? (
        <CancelOrderDialog
          order={po}
          open
          onOpenChange={(open) => !open && setCancelling(false)}
          onDone={setNotice}
        />
      ) : null}
      {closing && actions.close ? (
        <CloseOrderDialog
          order={po}
          lines={lines}
          closeLabel={actions.close}
          open
          onOpenChange={(open) => !open && setClosing(false)}
          onDone={setNotice}
        />
      ) : null}
    </div>
  );
}
