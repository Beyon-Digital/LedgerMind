//! One purchase order: who it is to and where it stands, what can be done to it,
//! its lines, the receipts and returns against it, the bills matched to it and
//! its history.

import React, { useState } from "react";
import { View } from "react-native";
import { useLocalSearchParams, useRouter } from "expo-router";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { formatMoney } from "@finops/api-client";
import {
  Button,
  EmptyState,
  ErrorState,
  NativeButton,
  NativeForm,
  NativeHost,
  NativeRow,
  NativeSection,
  Notice,
} from "@finops/ui-native";

import { ScreenShell } from "../../components/shell";
import {
  billableLines,
  BILLING,
  cancelConsequence,
  cancelPurchaseOrder,
  decidePurchaseOrder,
  eventLabel,
  getPurchaseOrder,
  isPutIntoStockCandidate,
  LIFECYCLE,
  listOrderMatches,
  listPoEvents,
  listPoLines,
  listPoReceipts,
  matchWords,
  orderActions,
  orderKeys,
  orderName,
  orderRefusal,
  receivableLines,
  receiptKindLabel,
  receiptProgress,
  receiptStateWords,
  returnableLines,
  submitPurchaseOrder,
  type PoLineRow,
  type ReceiptRow,
} from "../../lib/purchase-orders";
import { stale, workspaceKeys } from "../../lib/query";
import { fmtDate, fmtDateTime } from "../../lib/workbench";
import { queryError, useActiveTenant } from "../../lib/ui-hooks";
import {
  MoveGoodsSheet,
  PutIntoStockSheet,
  RejectOrderSheet,
} from "./OrderSheets";
import { confirm, Loading } from "./shared";
import { useEntryKey } from "../../lib/attempt-key";

interface Part<T> {
  data?: T[];
  error: unknown;
  refetch: () => unknown;
}

/** One section's rows, with its own error and empty rows. */
function Rows<T>({
  title,
  part,
  empty,
  children,
}: {
  title: string;
  part: Part<T>;
  empty: string;
  children: (row: T) => React.ReactNode;
}): React.JSX.Element {
  return (
    <NativeSection title={title}>
      {part.error ? (
        <NativeRow
          title={queryError(part.error)}
          value="Try again"
          onPress={() => void part.refetch()}
        />
      ) : (part.data ?? []).length === 0 ? (
        <NativeRow title={empty} />
      ) : (
        (part.data ?? []).map(children)
      )}
    </NativeSection>
  );
}

function lineFacts(line: PoLineRow): string {
  return [
    `Ordered ${line.ordered_qty}${line.uom_code ? ` ${line.uom_code}` : ""}`,
    `Received ${line.received_qty}`,
    `Returned ${line.returned_qty}`,
    `Billed ${line.billed_qty}`,
    `Cancelled ${line.cancelled_qty}`,
    line.line_kind === "SERVICE" ? "Service" : "Goods",
    line.account_name ? `${line.account_number} ${line.account_name}` : null,
  ]
    .filter(Boolean)
    .join(" · ");
}

type Open =
  | { kind: "receive" | "return" | "reject" }
  | { kind: "put"; receipt: ReceiptRow }
  | null;

export function PurchaseOrderScreen(): React.JSX.Element {
  const router = useRouter();
  const { id = "" } = useLocalSearchParams<{ id: string }>();
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const key = orderKeys.order(tenant, id);
  const options = { staleTime: stale.accounts };
  const order = useQuery({
    ...options,
    queryKey: [...key, "header"],
    queryFn: ({ signal }) => getPurchaseOrder(id, { signal }),
  });
  const lines = useQuery({
    ...options,
    queryKey: [...key, "lines"],
    queryFn: ({ signal }) => listPoLines(id, { signal }),
  });
  const receipts = useQuery({
    ...options,
    queryKey: [...key, "receipts"],
    queryFn: ({ signal }) => listPoReceipts(id, { signal }),
  });
  const matches = useQuery({
    ...options,
    queryKey: [...key, "matches"],
    queryFn: ({ signal }) => listOrderMatches(id, { signal }),
  });
  const events = useQuery({
    ...options,
    queryKey: [...key, "events"],
    queryFn: ({ signal }) => listPoEvents(id, { signal }),
  });
  const [open, setOpen] = useState<Open>(null);
  const [done, setDone] = useState<string | null>(null);
  const attempt = useEntryKey("po-command");

  const command = useMutation({
    mutationFn: (what: "submit" | "approve" | "cancel") => {
      const attemptFor = attempt.key(what);
      if (what === "submit") return submitPurchaseOrder(id, attemptFor);
      if (what === "cancel") return cancelPurchaseOrder(id, attemptFor);
      return decidePurchaseOrder(id, "APPROVE", null, attemptFor);
    },
    onSuccess: async (_result, what) => {
      attempt.settle(undefined, what);
      setDone(
        what === "submit"
          ? "Order submitted for approval."
          : what === "cancel"
            ? "Order cancelled."
            : "Order approved.",
      );
      await client.invalidateQueries({
        queryKey: workspaceKeys.tenant(tenant),
      });
    },
    onError: (error, what) => attempt.settle(error, what),
  });

  const refresh = () => {
    void order.refetch();
    void lines.refetch();
    void receipts.refetch();
    void matches.refetch();
    void events.refetch();
  };

  const po = order.data;
  // The parts are native rows, which cannot draw a skeleton: they arrive with
  // the page.
  const arriving = [order, lines, receipts, matches, events].some(
    (part) => part.isPending,
  );
  if (arriving || order.error || !po) {
    return (
      <ScreenShell title="Purchase order">
        {arriving && !order.error ? (
          <Loading />
        ) : order.error ? (
          <ErrorState
            title="Couldn’t load the order"
            body={queryError(order.error)}
            onRetry={() => void order.refetch()}
          />
        ) : (
          <EmptyState
            icon="search"
            title="Order not found"
            action={
              <Button onPress={() => router.replace("/procurement" as never)}>
                Go to purchase orders
              </Button>
            }
          />
        )}
      </ScreenShell>
    );
  }

  const actions = orderActions(po.lifecycle);
  const rows = lines.data ?? [];
  const vendor = po.vendor_name ?? "Vendor";
  const canReceive = actions.receive && receivableLines(rows).length > 0;
  // A receipt not in stock yet has nothing to take back; wait for the receipts
  // before offering a return.
  const waiting = (receipts.data ?? []).some(isPutIntoStockCandidate);
  const returnables = actions.returnGoods && returnableLines(rows).length > 0;
  const canReturn = returnables && receipts.data !== undefined && !waiting;
  const canBill = actions.bill && billableLines(rows).length > 0;
  const busy = command.isPending;

  return (
    <ScreenShell
      title={po.po_ref ? `Order ${po.po_ref}` : `Order to ${vendor}`}
      scroll={false}
      bleed
      headerActions={[{ icon: "refresh", label: "Refresh", onPress: refresh }]}
    >
      <View style={{ paddingHorizontal: 16, gap: 8 }}>
        {done ? <Notice tone="positive">{done}</Notice> : null}
        {returnables && waiting ? (
          <Notice tone="warning">
            Put receipts into stock before returning.
          </Notice>
        ) : null}
        {command.error ? (
          <Notice tone="danger">
            {orderRefusal(
              command.error,
              "The order could not be updated. Try again.",
            )}
          </Notice>
        ) : null}
      </View>
      <NativeHost>
        <NativeForm>
          <NativeSection>
            <NativeRow
              title={vendor}
              subtitle={`Vendor · Created ${fmtDate(po.created_at)}`}
              onPress={() => router.push(`/contacts/${po.party_id}` as never)}
            />
            <NativeRow
              title="Total"
              amount={formatMoney(po.committed_total, po.currency)}
              value={LIFECYCLE[po.lifecycle].label}
              tone={LIFECYCLE[po.lifecycle].tone}
            />
            <NativeRow
              title={receiptProgress(po)}
              subtitle={BILLING[po.billing_state]}
            />
          </NativeSection>
          {actions.submit ||
          actions.decide ||
          actions.cancel ||
          canReceive ||
          canReturn ||
          canBill ? (
            <NativeSection>
              {actions.submit ? (
                <NativeButton
                  label={actions.submit}
                  disabled={busy}
                  onPress={() => command.mutate("submit")}
                />
              ) : null}
              {actions.decide ? (
                <NativeButton
                  label="Approve"
                  disabled={busy}
                  onPress={() =>
                    confirm(`Approve ${orderName(po)}?`, "Approve", () =>
                      command.mutate("approve"),
                    )
                  }
                />
              ) : null}
              {actions.decide ? (
                <NativeButton
                  variant="secondary"
                  label="Reject"
                  disabled={busy}
                  onPress={() => setOpen({ kind: "reject" })}
                />
              ) : null}
              {canReceive ? (
                <NativeButton
                  label="Receive goods"
                  disabled={busy}
                  onPress={() => setOpen({ kind: "receive" })}
                />
              ) : null}
              {canReturn ? (
                <NativeButton
                  variant="secondary"
                  label="Return goods"
                  disabled={busy}
                  onPress={() => setOpen({ kind: "return" })}
                />
              ) : null}
              {canBill ? (
                <NativeButton
                  variant="secondary"
                  label="Enter a bill"
                  disabled={busy}
                  onPress={() =>
                    router.push(`/purchases/bills/new?po=${id}` as never)
                  }
                />
              ) : null}
              {actions.cancel ? (
                <NativeButton
                  variant="plain"
                  label="Cancel order"
                  disabled={busy}
                  onPress={() =>
                    confirm(
                      `Cancel ${orderName(po)}?`,
                      "Cancel order",
                      () => command.mutate("cancel"),
                      cancelConsequence(po.lifecycle),
                    )
                  }
                />
              ) : null}
            </NativeSection>
          ) : null}
          <Rows title="Lines" part={lines} empty="This order has no lines.">
            {(line) => (
              <NativeRow
                key={line.po_line_id}
                title={line.description}
                subtitle={lineFacts(line)}
                amount={formatMoney(line.extended_amount, po.currency)}
                value={`${formatMoney(line.unit_price, po.currency)} each`}
              />
            )}
          </Rows>
          <Rows
            title="Receipts and returns"
            part={receipts}
            empty="No receipts yet."
          >
            {(receipt) => {
              const stockable =
                isPutIntoStockCandidate(receipt) && lines.data !== undefined;
              return (
                <NativeRow
                  key={receipt.receipt_id}
                  title={`${receiptKindLabel(receipt)} · ${receipt.receipt_ref}`}
                  subtitle={
                    stockable
                      ? `${fmtDate(receipt.doc_date)} · ${
                          receipt.goods_line_count > 0
                            ? "Put into stock"
                            : "Record in the books"
                        }`
                      : fmtDate(receipt.doc_date)
                  }
                  amount={formatMoney(receipt.total_value, receipt.currency)}
                  value={receiptStateWords(receipt)}
                  onPress={
                    stockable
                      ? () => setOpen({ kind: "put", receipt })
                      : undefined
                  }
                />
              );
            }}
          </Rows>
          <Rows
            title="Bills matched to this order"
            part={matches}
            empty="No matched bills yet."
          >
            {(match) => (
              <NativeRow
                key={match.match_id}
                title={`Bill ${match.vendor_reference}`}
                subtitle={`${fmtDate(match.created_at)} · ${match.line_count} ${
                  match.line_count === 1 ? "line" : "lines"
                } checked${
                  match.breach_count > 0
                    ? `, ${match.breach_count} outside the tolerance`
                    : ""
                }`}
                amount={formatMoney(match.declared_total, match.currency)}
                value={matchWords(match.status)}
                onPress={() =>
                  router.push(`/money/bills/${match.bill_id}` as never)
                }
              />
            )}
          </Rows>
          <Rows title="History" part={events} empty="Nothing yet.">
            {(event) => (
              <NativeRow
                key={event.event_id}
                title={eventLabel(event.kind)}
                subtitle={fmtDateTime(event.created_at)}
              />
            )}
          </Rows>
        </NativeForm>
      </NativeHost>
      {open?.kind === "receive" || open?.kind === "return" ? (
        <MoveGoodsSheet
          kind={open.kind === "receive" ? "RECEIPT" : "RETURN"}
          order={po}
          lines={rows}
          onClose={() => setOpen(null)}
          onDone={setDone}
        />
      ) : null}
      {open?.kind === "put" ? (
        <PutIntoStockSheet
          receipt={open.receipt}
          lines={rows}
          onClose={() => setOpen(null)}
          onDone={setDone}
        />
      ) : null}
      {open?.kind === "reject" ? (
        <RejectOrderSheet order={po} onClose={() => setOpen(null)} />
      ) : null}
    </ScreenShell>
  );
}
