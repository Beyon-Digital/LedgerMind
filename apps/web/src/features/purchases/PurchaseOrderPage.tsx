//! One purchase order: who it is to and where it stands, its lines with ordered,
//! received, returned, billed and cancelled quantities, the receipts recorded
//! against it, and its history. Below 768px each line becomes one block (the
//! description, then a label and value for each quantity) so nothing scrolls
//! sideways. Nothing here shows an id.

import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Ban, Check, FilePlus, PackagePlus, Send, Undo2, X } from "@finops/ui/icons";
import { PageHeader } from "@finops/ui";
import type { IconName } from "@finops/icons";
import {
  Button,
  EmptyState,
  IconChip,
  InlineError,
  SectionTitle,
  Skeleton,
} from "@finops/ui/primitives";

import { stale } from "../../lib/query";
import { Link, navigate } from "../../lib/router";
import { queryError } from "../../lib/ui-hooks";
import { partyInitials } from "../contacts/partyModel";
import { IconFact } from "../inventory/IconFact";
import { MovementNotice } from "../inventory/MovementParts";
import { fmtDate, fmtDateTime } from "../workbench/helpers";
import {
  CancelOrderDialog,
  RejectOrderDialog,
  useApproveOrder,
  useSubmitOrder,
} from "./OrderActions";
import {
  billingProgress,
  eventIcon,
  eventLabel,
  orderActions,
  receiptProgress,
} from "./orderModel";
import { GrniTieOutPanel } from "./GrniTieOutPanel";
import { billableLines } from "./matchModel";
import { useOrderMatches } from "./matchData";
import { MatchStatusBadge } from "./MatchParts";
import { PutIntoStockDialog } from "./PutIntoStockDialog";
import { ReceiveGoodsDialog } from "./ReceiveGoodsDialog";
import { ReceiptBadge, StatusBadge, receiptKindLabel } from "./PurchaseParts";
import { NEW_BILL_PATH, PURCHASES_PATH } from "./purchasePaths";
import {
  getPurchaseOrder,
  listPoEvents,
  listPoLines,
  listPoReceipts,
  purchaseKeys,
  type PoLineRow,
  type ReceiptRow,
} from "./purchasesApi";
import { isPutIntoStockCandidate, receivableLines, returnableLines } from "./receiveModel";
import { ReturnGoodsDialog } from "./ReturnGoodsDialog";
import { formatAmount } from "@finops/api-client";

/** Goods in, goods sent back, or a service accepted. */
function receiptIcon(receipt: ReceiptRow): IconName {
  if (receipt.doc_kind === "RETURN") return "back";
  return receipt.goods_line_count === 0 ? "tool" : "inbox";
}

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

const COLUMN_HEADS = ["Ordered", "Received", "Returned", "Billed", "Cancelled"] as const;

function Lines({
  lines,
  total,
  currency,
}: {
  lines: PoLineRow[];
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
            key={line.po_line_id}
            className="grid grid-cols-1 gap-2 border-b border-border py-3 @3xl:grid-cols-12 @3xl:items-baseline @3xl:gap-3"
          >
            <div className="flex min-w-0 flex-col gap-1 @3xl:col-span-3">
              <span className="text-sm font-medium text-text">{line.description}</span>
              <span className="text-xs text-text-3">
                {[
                  line.line_kind === "SERVICE" ? "Service" : "Goods",
                  line.uom_code,
                  line.stock_linked ? "Tracked in stock" : null,
                  line.account_name ? `${line.account_number} ${line.account_name}` : null,
                ]
                  .filter(Boolean)
                  .join(" · ")}
              </span>
            </div>
            <Quantity label="Ordered" value={line.ordered_qty} />
            <Quantity label="Received" value={line.received_qty} />
            <Quantity label="Returned" value={line.returned_qty} />
            <Quantity label="Billed" value={line.billed_qty} />
            <Quantity label="Cancelled" value={line.cancelled_qty} />
            <div className="flex items-baseline justify-between gap-3 @3xl:col-span-2 @3xl:justify-end">
              <span className="text-xs text-text-3 @3xl:sr-only">Unit price</span>
              <span className="text-sm whitespace-nowrap tabular-nums text-text">
                {formatAmount(line.unit_price, currency)}
              </span>
            </div>
            <div className="flex items-baseline justify-between gap-3 @3xl:col-span-2 @3xl:justify-end">
              <span className="text-xs text-text-3 @3xl:sr-only">Amount</span>
              <span className="text-sm font-medium whitespace-nowrap tabular-nums text-text">
                {formatAmount(line.extended_amount, currency)}
              </span>
            </div>
          </li>
        ))}
      </ul>
      <p className="m-0 flex items-baseline justify-between gap-3 py-3 text-sm text-text-2 @3xl:justify-end">
        <span>Order total</span>
        <span className="text-base font-semibold tabular-nums text-text">
          {formatAmount(total, currency)}
        </span>
      </p>
    </div>
  );
}

export function PurchaseOrderPage({ id }: { id: string }): React.JSX.Element {
  const order = useQuery({
    queryKey: purchaseKeys.order(id),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => getPurchaseOrder(id, { signal }),
  });
  const lines = useQuery({
    queryKey: purchaseKeys.lines(id),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listPoLines(id, { signal }),
  });
  const receipts = useQuery({
    queryKey: purchaseKeys.receipts(id),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listPoReceipts(id, { signal }),
  });
  const events = useQuery({
    queryKey: purchaseKeys.events(id),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listPoEvents(id, { signal }),
  });
  const matches = useOrderMatches(id);
  const submit = useSubmitOrder(id);
  const approve = useApproveOrder(id);
  const [cancelling, setCancelling] = useState(false);
  const [rejecting, setRejecting] = useState(false);
  const [receiving, setReceiving] = useState(false);
  const [returning, setReturning] = useState(false);
  const [putting, setPutting] = useState<ReceiptRow | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  if (order.isPending) {
    return (
      <div className="lm-page">
        <PageHeader title="Purchase order" />
        <div className="mt-4 max-w-app px-2">
          <SectionSkeleton label="Loading the order" />
        </div>
      </div>
    );
  }
  if (order.error) {
    return (
      <div className="lm-page">
        <PageHeader title="Purchase order" />
        <div className="mt-4 px-2">
          <SectionError message={queryError(order.error)} onRetry={() => void order.refetch()} />
        </div>
      </div>
    );
  }
  const po = order.data;
  if (!po) {
    return (
      <div className="lm-page">
        <PageHeader title="Purchase order" />
        <div className="mt-4 px-2">
          <EmptyState
            icon="search"
            message="Order not found."
            action={
              <Button variant="primary" onClick={() => navigate(PURCHASES_PATH)}>
                Go to purchases
              </Button>
            }
          />
        </div>
      </div>
    );
  }

  const actions = orderActions(po.lifecycle);
  const vendor = po.vendor_name ?? "Vendor";
  const title = po.po_ref ? `Order ${po.po_ref}` : `Order to ${vendor}`;
  const busy = submit.pending || approve.pending;
  const actionError = submit.error ?? approve.error;
  const rows = lines.data ?? [];
  const canReceive = actions.receive && receivableLines(rows).length > 0;
  // A receipt that is not in stock yet has put nothing into stock or the books,
  // so there is nothing to take back until it is processed. Wait for the
  // receipts to load before offering a return.
  const waitingForStock = (receipts.data ?? []).some(isPutIntoStockCandidate);
  const canReturn =
    actions.returnGoods &&
    returnableLines(rows).length > 0 &&
    receipts.data !== undefined &&
    !waitingForStock;
  const returnBlocked = actions.returnGoods && returnableLines(rows).length > 0 && waitingForStock;
  // Goods have arrived and some are not billed yet: a bill can be raised from
  // the order, with the quantities and prices filled in.
  const canBill =
    ["PARTIALLY_RECEIVED", "RECEIVED", "CLOSED"].includes(po.lifecycle) &&
    billableLines(rows).length > 0;

  return (
    <div className="lm-page">
      <PageHeader title={title} subtitle={`Created ${fmtDate(po.created_at)}`} />
      <div className="mt-4 flex max-w-app flex-col gap-8 px-2">
        <section aria-label="Order summary" className="flex flex-col gap-4">
          <dl className="m-0 grid grid-cols-1 gap-4 sm:grid-cols-2">
            <IconFact initials={partyInitials(vendor)} label="Vendor">
              {po.vendor_name ? (
                // The legacy link colour is violet and outranks utilities, so the
                // accent comes from the parent, which the link inherits from.
                <span className="text-accent">
                  <Link
                    href={`/app/tools/vendors/${encodeURIComponent(po.party_id)}`}
                    data-slot="link"
                    className="hover:underline"
                  >
                    {po.vendor_name}
                  </Link>
                </span>
              ) : (
                vendor
              )}
            </IconFact>
            <IconFact icon="info" label="Status">
              <StatusBadge lifecycle={po.lifecycle} />
            </IconFact>
            <IconFact icon="money" label="Total">
              <span className="whitespace-nowrap tabular-nums">
                {formatAmount(po.committed_total, po.currency)}
              </span>
            </IconFact>
            <IconFact icon="package" label="Receipt and billing">
              {receiptProgress(po)} · {billingProgress(po.billing_state)}
            </IconFact>
          </dl>
          {notice ? <MovementNotice message={notice} onDismiss={() => setNotice(null)} /> : null}
          {returnBlocked ? (
            <p className="m-0 text-sm text-text-2">Put receipts into stock before returning.</p>
          ) : null}
          {actions.submit ||
          actions.decide ||
          actions.cancel ||
          canReceive ||
          canReturn ||
          canBill ? (
            <div className="flex flex-wrap items-center gap-2">
              {actions.submit ? (
                <Button variant="primary" disabled={busy} onClick={submit.start}>
                  <Send aria-hidden="true" />
                  {submit.pending ? "Submitting…" : actions.submit}
                </Button>
              ) : null}
              {actions.decide ? (
                <>
                  <Button variant="primary" disabled={busy} onClick={approve.start}>
                    <Check aria-hidden="true" />
                    {approve.pending ? "Approving…" : "Approve"}
                  </Button>
                  <Button variant="secondary" disabled={busy} onClick={() => setRejecting(true)}>
                    <X aria-hidden="true" />
                    Reject
                  </Button>
                </>
              ) : null}
              {canReceive ? (
                <Button variant="primary" disabled={busy} onClick={() => setReceiving(true)}>
                  <PackagePlus aria-hidden="true" />
                  Receive goods
                </Button>
              ) : null}
              {canReturn ? (
                <Button variant="destructive" disabled={busy} onClick={() => setReturning(true)}>
                  <Undo2 aria-hidden="true" />
                  Return goods
                </Button>
              ) : null}
              {canBill ? (
                <Button
                  variant="secondary"
                  disabled={busy}
                  onClick={() => navigate(`${NEW_BILL_PATH}?po=${encodeURIComponent(id)}`)}
                >
                  <FilePlus aria-hidden="true" />
                  Enter a bill
                </Button>
              ) : null}
              {actions.cancel ? (
                <Button variant="destructive" disabled={busy} onClick={() => setCancelling(true)}>
                  <Ban aria-hidden="true" />
                  Cancel order
                </Button>
              ) : null}
            </div>
          ) : null}
          {actionError ? <InlineError message={actionError} /> : null}
        </section>

        <section aria-labelledby="po-lines" className="flex flex-col gap-3">
          <SectionTitle id="po-lines" icon="document">
            Lines
          </SectionTitle>
          {lines.isPending ? (
            <SectionSkeleton label="Loading the lines" />
          ) : lines.error ? (
            <SectionError message={queryError(lines.error)} onRetry={() => void lines.refetch()} />
          ) : rows.length === 0 ? (
            <EmptyState icon="document" message="This order has no lines." />
          ) : (
            <Lines lines={rows} total={po.committed_total} currency={po.currency} />
          )}
        </section>

        <section aria-labelledby="po-receipts" className="flex flex-col gap-3">
          <SectionTitle id="po-receipts" icon="inbox">
            Receipts and returns
          </SectionTitle>
          {receipts.isPending ? (
            <SectionSkeleton label="Loading the receipts" />
          ) : receipts.error ? (
            <SectionError
              message={queryError(receipts.error)}
              onRetry={() => void receipts.refetch()}
            />
          ) : (receipts.data ?? []).length === 0 ? (
            <EmptyState icon="inbox" message="No receipts yet." />
          ) : (
            <ul aria-label="Receipts" className="m-0 flex list-none flex-col p-0">
              {(receipts.data ?? []).map((receipt) => (
                <li
                  key={receipt.receipt_id}
                  className="flex flex-wrap items-center justify-between gap-3 border-b border-border py-3"
                >
                  <div className="flex min-w-0 items-center gap-3">
                    <IconChip icon={receiptIcon(receipt)} size="sm" />
                    <div className="flex min-w-0 flex-col gap-1">
                      <span className="text-sm font-medium text-text">
                        {receiptKindLabel(receipt)} · {receipt.receipt_ref}
                      </span>
                      <span className="text-xs text-text-3">
                        {fmtDate(receipt.doc_date)} ·{" "}
                        <span className="whitespace-nowrap tabular-nums">
                          {formatAmount(receipt.total_value, receipt.currency)}
                        </span>
                      </span>
                    </div>
                  </div>
                  <div className="flex flex-wrap items-center gap-2">
                    <ReceiptBadge receipt={receipt} />
                    {isPutIntoStockCandidate(receipt) && !lines.isPending && !lines.error ? (
                      <Button
                        size="compact"
                        variant="secondary"
                        onClick={() => setPutting(receipt)}
                      >
                        <PackagePlus aria-hidden="true" />
                        {receipt.goods_line_count > 0 ? "Put into stock" : "Record in the books"}
                      </Button>
                    ) : null}
                  </div>
                </li>
              ))}
            </ul>
          )}
        </section>

        <section aria-labelledby="po-matches" className="flex flex-col gap-3">
          <SectionTitle id="po-matches" icon="receipt">
            Bills matched to this order
          </SectionTitle>
          {matches.isPending ? (
            <SectionSkeleton label="Loading the matches" />
          ) : matches.error ? (
            <SectionError
              message={queryError(matches.error)}
              onRetry={() => void matches.refetch()}
            />
          ) : (matches.data ?? []).length === 0 ? (
            <EmptyState icon="receipt" message="No matched bills yet." />
          ) : (
            <ul aria-label="Matches" className="m-0 flex list-none flex-col p-0">
              {(matches.data ?? []).map((match) => (
                <li
                  key={match.match_id}
                  className="flex flex-wrap items-center justify-between gap-3 border-b border-border py-3"
                >
                  <div className="flex min-w-0 flex-col gap-1">
                    <span className="text-sm font-medium text-text">
                      <span className="text-accent">
                        <Link
                          href={`/app/money/bills/${encodeURIComponent(match.bill_id)}`}
                          data-slot="link"
                          className="hover:underline"
                        >
                          Bill {match.vendor_reference}
                        </Link>
                      </span>
                    </span>
                    <span className="text-xs text-text-3">
                      {fmtDate(match.created_at)} ·{" "}
                      <span className="whitespace-nowrap tabular-nums">
                        {formatAmount(match.declared_total, match.currency)}
                      </span>{" "}
                      · {match.line_count} {match.line_count === 1 ? "line" : "lines"} checked
                      {match.breach_count > 0
                        ? `, ${match.breach_count} outside the tolerance`
                        : ""}
                    </span>
                  </div>
                  <MatchStatusBadge status={match.status} />
                </li>
              ))}
            </ul>
          )}
        </section>

        <GrniTieOutPanel bookId={po.book_id} />

        <section aria-labelledby="po-history" className="flex flex-col gap-3">
          <SectionTitle id="po-history" icon="clock">
            History
          </SectionTitle>
          {events.isPending ? (
            <SectionSkeleton label="Loading the history" />
          ) : events.error ? (
            <SectionError
              message={queryError(events.error)}
              onRetry={() => void events.refetch()}
            />
          ) : (
            <ol aria-label="History" className="m-0 flex list-none flex-col p-0">
              {(events.data ?? []).map((event) => (
                <li
                  key={event.event_id}
                  className="flex flex-wrap items-center justify-between gap-3 border-b border-border py-2"
                >
                  <span className="flex items-center gap-3 text-sm text-text">
                    <IconChip icon={eventIcon(event.kind)} size="sm" tone="muted" />
                    {eventLabel(event.kind)}
                  </span>
                  <span className="text-xs tabular-nums text-text-3">
                    {fmtDateTime(event.created_at)}
                  </span>
                </li>
              ))}
            </ol>
          )}
        </section>
      </div>
      {cancelling ? (
        <CancelOrderDialog order={po} open onOpenChange={(open) => !open && setCancelling(false)} />
      ) : null}
      {rejecting ? (
        <RejectOrderDialog order={po} open onOpenChange={(open) => !open && setRejecting(false)} />
      ) : null}
      {receiving ? (
        <ReceiveGoodsDialog
          order={po}
          lines={rows}
          onOpenChange={(open) => !open && setReceiving(false)}
          onDone={setNotice}
        />
      ) : null}
      {returning ? (
        <ReturnGoodsDialog
          order={po}
          lines={rows}
          onOpenChange={(open) => !open && setReturning(false)}
          onDone={setNotice}
        />
      ) : null}
      {putting ? (
        <PutIntoStockDialog
          receipt={putting}
          orderLines={rows}
          onOpenChange={(open) => !open && setPutting(null)}
          onDone={setNotice}
        />
      ) : null}
    </div>
  );
}
