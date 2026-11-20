//! Match a bill to a purchase order. The person chooses the order, then for each
//! bill line the order line it bills, and whether to check it two-way (the order
//! and the bill) or three-way (also the receipt lines that funded it, with the
//! quantity taken from each). Before anything is sent the dialog shows, for each
//! line, how the bill's price and quantity differ from the order and whether
//! that is inside the tolerance policy. The server makes the decision: a match
//! outside the tolerance is recorded and waits for an approver.

import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Button, Field, Input, InlineError, Select, Skeleton } from "@finops/ui/primitives";

import { usePrimaryBook } from "../../lib/finance";
import { stale, workspaceKeys } from "../../lib/query";
import { queryError } from "../../lib/ui-hooks";
import { useAttempt } from "../inventory/movementData";
import { MovementDialog } from "../inventory/MovementParts";
import { fmtDate } from "../workbench/helpers";
import { matchRefusal } from "./matchErrors";
import {
  applyBillMatch,
  getMatchPolicy,
  listBillLines,
  listFundableReceiptLines,
  matchKeys,
  type BillLine,
  type FundableReceiptLine,
  type MatchMode,
  type MatchPolicy,
} from "./matchApi";
import {
  billableLines,
  billableOrders,
  billableQty,
  initialEntries,
  matchChecks,
  matchLineInputs,
  percentText,
  previewLine,
  qty,
  type Entries,
  type LineEntry,
} from "./matchModel";
import { ToleranceBadge } from "./MatchParts";
import { priceText } from "./orderModel";
import {
  listPoLines,
  listPurchaseOrders,
  purchaseKeys,
  type PoLineRow,
  type PurchaseOrderRow,
} from "./purchasesApi";
import { formatQty } from "../inventory/decimal";

/** What matching needs to know about a bill. */
export interface BillToMatch {
  bill_id: string;
  header_id: string;
  party_id: string;
  currency: string;
  book_id: string | null;
  vendor_reference: string;
}

const NOT_MATCHED = "none";

const MODE_OPTIONS: ReadonlyArray<{ value: MatchMode; label: string }> = [
  { value: "TWO_WAY", label: "Two-way: the order and the bill" },
  { value: "THREE_WAY", label: "Three-way: also the receipt lines" },
];

function orderLabel(order: PurchaseOrderRow): string {
  return `${order.po_ref ? `Order ${order.po_ref}` : "Order"} · ${fmtDate(order.created_at)} · ${order.committed_total} ${order.currency}`;
}

function toleranceSentence(policy: MatchPolicy | null | undefined): string {
  if (policy === undefined) return "";
  if (!policy) {
    return "No tolerance is set for this book, so any difference from the order waits for an approver.";
  }
  const price = percentText(qty(policy.price_tolerance_pct));
  const quantity = percentText(qty(policy.qty_tolerance_pct));
  return `The tolerance is ${price} on price and ${quantity} on quantity. A line outside it waits for an approver.`;
}

function LinePreviewBlock({
  billLine,
  entry,
  orderLine,
  receiptLines,
  policy,
}: {
  billLine: BillLine;
  entry: LineEntry;
  orderLine: PoLineRow;
  receiptLines: readonly FundableReceiptLine[];
  policy: MatchPolicy | null;
}): React.JSX.Element {
  const preview = previewLine({ billLine, entry, orderLine, receiptLines, policy });
  if (preview.problem) {
    return (
      <p role="status" className="m-0 text-sm text-text-2">
        {preview.problem}
      </p>
    );
  }
  const outside = preview.priceOutside || preview.qtyOutside;
  const difference = formatQty(preview.priceDifference);
  const priceSentence =
    difference === "0"
      ? `The price is the order's price, ${priceText(orderLine.unit_price)}.`
      : `The bill charges ${priceText(billLine.unit_price)} a unit against ${priceText(orderLine.unit_price)} on the order, ${difference.startsWith("-") ? "less" : "more"} by ${difference.replace("-", "")}${preview.pricePercent ? ` (${percentText(preview.pricePercent)})` : ""}.`;
  const quantitySentence =
    preview.excess.units > 0n
      ? `Receipts fund ${formatQty(preview.funded)}, which is ${formatQty(preview.excess)} more than the ${billLine.quantity} billed (${percentText(preview.qtyPercent)} over).`
      : preview.shortfall.units === 0n
        ? `Receipts fund all ${formatQty(preview.funded)} billed.`
        : `Receipts fund ${formatQty(preview.funded)} of the ${billLine.quantity} billed (${percentText(preview.qtyPercent)} is not funded).`;
  return (
    <div role="status" className="flex flex-col items-start gap-2 text-sm text-text-2">
      <p className="m-0">{priceSentence}</p>
      <p className="m-0">{quantitySentence}</p>
      <ToleranceBadge outside={outside} />
    </div>
  );
}

function ThreeWayInputs({
  receiptLines,
  entry,
  onChange,
}: {
  receiptLines: readonly FundableReceiptLine[];
  entry: LineEntry;
  onChange: (receiptLineId: string, text: string) => void;
}): React.JSX.Element {
  const usable = receiptLines.filter((r) => entry.poLineId === r.po_line_id);
  if (usable.length === 0) {
    return (
      <p className="m-0 text-sm text-text-2">
        No receipt of this order line has anything left to bill.
      </p>
    );
  }
  return (
    <ul aria-label="Receipt lines" className="m-0 flex list-none flex-col gap-3 p-0">
      {usable.map((receipt) => (
        <li key={receipt.receipt_line_id}>
          <Field
            label={`Receipt ${receipt.receipt_ref}, ${fmtDate(receipt.doc_date)}`}
            help={`${receipt.free} left to bill, of ${receipt.quantity} received.`}
          >
            {(c) => (
              <Input
                {...c}
                value={entry.allocations[receipt.receipt_line_id] ?? ""}
                inputMode="decimal"
                autoComplete="off"
                className="tabular-nums"
                onChange={(e) => onChange(receipt.receipt_line_id, e.target.value)}
              />
            )}
          </Field>
        </li>
      ))}
    </ul>
  );
}

export function MatchBillDialog({
  bill,
  onOpenChange,
  onDone,
}: {
  bill: BillToMatch;
  onOpenChange: (open: boolean) => void;
  onDone: (message: string) => void;
}): React.JSX.Element {
  const client = useQueryClient();
  const primary = usePrimaryBook();
  const bookId = bill.book_id ?? primary.data ?? null;
  const attempt = useAttempt("bill-match");
  const [orderChoice, setOrderChoice] = useState<string | null>(null);
  const [edited, setEdited] = useState<Entries | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [pending, setPending] = useState(false);
  const [submitted, setSubmitted] = useState(false);

  const billLines = useQuery({
    queryKey: matchKeys.billLines(bill.header_id),
    staleTime: stale.accounts,
    queryFn: ({ signal }) => listBillLines(bill.header_id, { signal }),
  });
  const orders = useQuery({
    queryKey: matchKeys.vendorOrders(bill.party_id),
    staleTime: stale.accounts,
    queryFn: ({ signal }) =>
      listPurchaseOrders({ party_id: bill.party_id, limit: 100 }, { signal }),
  });
  const policy = useQuery({
    queryKey: matchKeys.policy(bookId),
    staleTime: stale.accounts,
    enabled: bookId != null,
    queryFn: ({ signal }) => getMatchPolicy(bookId as string, { signal }),
  });
  const candidates = billableOrders(orders.data?.items ?? [], bill.currency);
  const poId = orderChoice ?? (candidates.length === 1 ? (candidates[0]?.po_id ?? null) : null);
  const orderLines = useQuery({
    queryKey: purchaseKeys.lines(poId ?? "none"),
    staleTime: stale.accounts,
    enabled: poId != null,
    queryFn: ({ signal }) => listPoLines(poId as string, { signal }),
  });
  const receiptLines = useQuery({
    queryKey: matchKeys.receiptLines(poId ?? "none"),
    staleTime: stale.accounts,
    enabled: poId != null,
    queryFn: ({ signal }) => listFundableReceiptLines(poId as string, { signal }),
  });

  const lines = billLines.data ?? [];
  const available = orderLines.data ?? [];
  const entries: Entries =
    edited ?? (billLines.data && orderLines.data ? initialEntries(lines, available) : {});
  const receipts = receiptLines.data ?? [];
  const checks = matchChecks({
    billLines: lines,
    entries,
    orderLines: available,
    receiptLines: receipts,
    policy: policy.data ?? null,
  });
  const loading = billLines.isPending || orders.isPending || policy.isPending;
  const loadError = billLines.error ?? orders.error ?? policy.error ?? orderLines.error;
  const ready = !loading && !loadError && poId != null && orderLines.data != null;

  const change = (lineId: string, patch: Partial<LineEntry>) =>
    setEdited({ ...entries, [lineId]: { ...(entries[lineId] as LineEntry), ...patch } });

  const send = async () => {
    setSubmitted(true);
    setError(null);
    if (!ready || checks.problems.length > 0) return;
    setPending(true);
    try {
      const result = await applyBillMatch(
        { bill_id: bill.bill_id, lines: matchLineInputs(lines, entries) },
        attempt.key(),
        bookId,
      );
      attempt.succeeded();
      await client.invalidateQueries({ queryKey: workspaceKeys.tenant() });
      onDone(
        result.status === "PENDING_TOLERANCE"
          ? "The bill is matched, but a line is outside the tolerance. An approver has to approve or reject the match before the bill can be posted."
          : "The bill is matched to the order and is inside the tolerance.",
      );
      onOpenChange(false);
    } catch (reason) {
      attempt.failed(reason);
      setError(matchRefusal(reason, "The match could not be recorded. Nothing was recorded."));
    } finally {
      setPending(false);
    }
  };

  const noOrders = !loading && !loadError && candidates.length === 0;

  return (
    <MovementDialog
      title="Match to purchase order"
      description={`Check bill ${bill.vendor_reference} against an order and what was received.`}
      formId="match-bill-form"
      submitLabel="Match bill"
      pending={pending}
      pendingLabel="Matching…"
      submitDisabled={!ready}
      locked={attempt.unconfirmed}
      onOpenChange={attempt.close(onOpenChange)}
      error={error}
      onSubmit={() => void send()}
    >
      {loading ? (
        <div
          role="status"
          aria-label="Loading the bill and its orders"
          className="flex flex-col gap-2"
        >
          <Skeleton className="h-10 w-full" />
          <Skeleton className="h-10 w-full" />
        </div>
      ) : null}
      {loadError ? (
        <InlineError
          message={queryError(loadError)}
          action={
            <Button
              size="compact"
              onClick={() => {
                void billLines.refetch();
                void orders.refetch();
                void policy.refetch();
                void orderLines.refetch();
              }}
            >
              Try again
            </Button>
          }
        />
      ) : null}
      {noOrders ? (
        <p className="m-0 text-sm text-text-2">
          This vendor has no purchase order in {bill.currency} with goods received. Receive the
          goods against the order first, then match the bill.
        </p>
      ) : null}
      {!loading && !loadError && candidates.length > 0 ? (
        <>
          <Field label="Purchase order" required>
            {(c) => (
              <Select
                key={poId ? "chosen" : "empty"}
                id={c.id}
                aria-describedby={c["aria-describedby"]}
                value={poId}
                placeholder="Choose an order"
                onValueChange={(next) => {
                  setOrderChoice(next);
                  setEdited(null);
                }}
                options={candidates.map((order) => ({
                  value: order.po_id,
                  label: orderLabel(order),
                }))}
              />
            )}
          </Field>
          {policy.data !== undefined ? (
            <p className="m-0 text-sm text-text-2">{toleranceSentence(policy.data)}</p>
          ) : null}
        </>
      ) : null}
      {poId != null && orderLines.isPending ? (
        <div role="status" aria-label="Loading the order lines" className="flex flex-col gap-2">
          <Skeleton className="h-10 w-full" />
        </div>
      ) : null}
      {ready ? (
        <ul aria-label="Bill lines" className="m-0 flex list-none flex-col gap-6 p-0">
          {lines.map((billLine) => {
            const entry = entries[billLine.line_id] as LineEntry;
            const orderLine = available.find((l) => l.po_line_id === entry.poLineId) ?? null;
            const options = billableLines(available);
            if (orderLine && !options.some((l) => l.po_line_id === orderLine.po_line_id)) {
              options.push(orderLine);
            }
            return (
              <li
                key={billLine.line_id}
                className="flex flex-col gap-3 border-b border-border pb-6 last:border-b-0 last:pb-0"
              >
                <div className="flex flex-col gap-1">
                  <span className="text-sm font-medium text-text">{billLine.description}</span>
                  <span className="text-xs tabular-nums text-text-3">
                    {billLine.quantity} at {priceText(billLine.unit_price)}
                  </span>
                </div>
                <Field label="Order line">
                  {(c) => (
                    <Select
                      key={entry.poLineId ? "chosen" : "empty"}
                      id={c.id}
                      aria-describedby={c["aria-describedby"]}
                      value={entry.poLineId ?? NOT_MATCHED}
                      onValueChange={(next) =>
                        change(billLine.line_id, {
                          poLineId: next === NOT_MATCHED ? null : next,
                          allocations: {},
                        })
                      }
                      options={[
                        { value: NOT_MATCHED, label: "Not matched to the order" },
                        ...options.map((l) => ({
                          value: l.po_line_id,
                          label: `${l.description} · ${formatQty(billableQty(l))}${l.uom_code ? ` ${l.uom_code}` : ""} to bill`,
                        })),
                      ]}
                    />
                  )}
                </Field>
                {orderLine ? (
                  <>
                    <Field label="How to check it">
                      {(c) => (
                        <Select
                          id={c.id}
                          aria-describedby={c["aria-describedby"]}
                          value={entry.mode}
                          onValueChange={(next) =>
                            change(billLine.line_id, {
                              mode: next as MatchMode,
                              allocations: {},
                            })
                          }
                          options={MODE_OPTIONS}
                        />
                      )}
                    </Field>
                    {entry.mode === "THREE_WAY" ? (
                      <ThreeWayInputs
                        receiptLines={receipts}
                        entry={entry}
                        onChange={(receiptLineId, text) =>
                          change(billLine.line_id, {
                            allocations: { ...entry.allocations, [receiptLineId]: text },
                          })
                        }
                      />
                    ) : null}
                    <LinePreviewBlock
                      billLine={billLine}
                      entry={entry}
                      orderLine={orderLine}
                      receiptLines={receipts}
                      policy={policy.data ?? null}
                    />
                  </>
                ) : null}
              </li>
            );
          })}
        </ul>
      ) : null}
      {ready && checks.willWait && checks.problems.length === 0 ? (
        <p role="status" className="m-0 text-sm text-text">
          A line is outside the tolerance, so this match will wait for an approver. The bill cannot
          be posted until it is decided.
        </p>
      ) : null}
      {submitted && checks.problems.length > 0 ? (
        <ul aria-label="To fix" className="m-0 flex list-none flex-col gap-1 p-0">
          {checks.problems.map((problem) => (
            <li key={problem}>
              <InlineError message={problem} />
            </li>
          ))}
        </ul>
      ) : null}
    </MovementDialog>
  );
}
