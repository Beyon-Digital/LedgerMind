//! One sales order: who it is for and where it stands, its next steps, its
//! lines and what was delivered or returned. Confirming, closing and cancelling
//! cannot be taken back, so each asks first. Nothing here shows an id.

import React, { useState } from "react";
import { View } from "react-native";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useLocalSearchParams, useRouter } from "expo-router";
import { formatMoney } from "@finops/api-client";
import {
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
import { useBaseCurrency } from "../../lib/base-currency";
import { useCan } from "../../lib/items";
import { invalidateMoneyInWrites, stale } from "../../lib/query";
import {
  cancelSalesOrder,
  canReturn,
  closeConsequence,
  closeSalesOrder,
  confirmSalesOrder,
  deliveryProgress,
  draftInvoiceFromOrder,
  getSalesOrder,
  hasQuantity,
  LIFECYCLE_WORDS,
  listOrderDeliveries,
  orderActions,
  salesOrderKeys,
  type ConfirmedOrder,
  type Delivery,
  type SalesLine,
  type SalesOrderDetail,
} from "../../lib/sales";
import { queryError, shortDate, useActiveTenant } from "../../lib/ui-hooks";
import { LaneLoading } from "../money/shared";
import { DeliverSheet, ReturnSheet } from "./DeliverySheets";
import { confirmFirst, useSalesCommand } from "./parts";

function confirmedSentence(result: ConfirmedOrder, currency: string): string {
  const parts = [
    result.orderNumber
      ? `Order ${result.orderNumber} is confirmed.`
      : "The order is confirmed.",
  ];
  if (result.reserved > 0) {
    parts.push(
      `Stock reserved for ${result.reserved} ${result.reserved === 1 ? "line" : "lines"}.`,
    );
  }
  if (result.creditWarning) {
    parts.push(
      `Over credit limit: ${formatMoney(result.creditWarning.exposure, currency)} of ${formatMoney(result.creditWarning.credit_limit, currency)}.`,
    );
  }
  return parts.join(" ");
}

function lineQuantities(line: SalesLine): string {
  const unit = line.uom_code ? ` ${line.uom_code}` : "";
  return [
    `Ordered ${line.ordered_qty}${unit}`,
    `Delivered ${line.delivered_qty}`,
    hasQuantity(line.returned_qty) ? `Returned ${line.returned_qty}` : null,
    `Invoiced ${line.invoiced_qty}`,
    hasQuantity(line.cancelled_qty) ? `Cancelled ${line.cancelled_qty}` : null,
  ]
    .filter(Boolean)
    .join(" · ");
}

export function SalesOrderScreen(): React.JSX.Element {
  const id = useLocalSearchParams<{ id: string }>().id ?? "";
  const tenant = useActiveTenant();
  const order = useQuery({
    queryKey: salesOrderKeys.order(tenant, id),
    staleTime: stale.feed,
    queryFn: ({ signal }) => getSalesOrder(id, { signal }),
  });

  if (order.isPending) {
    return (
      <ScreenShell title="Sales order">
        <LaneLoading />
      </ScreenShell>
    );
  }
  if (order.isError || !order.data) {
    return (
      <ScreenShell title="Sales order">
        {order.isError ? (
          <ErrorState
            title="Couldn’t load the order"
            body={queryError(order.error)}
            onRetry={() => void order.refetch()}
          />
        ) : (
          <EmptyState icon="search" title="Order not found" />
        )}
      </ScreenShell>
    );
  }
  return <OrderView order={order.data} onReload={() => void order.refetch()} />;
}

function OrderView({
  order,
  onReload,
}: {
  order: SalesOrderDetail;
  onReload: () => void;
}): React.JSX.Element {
  const router = useRouter();
  const tenant = useActiveTenant();
  const client = useQueryClient();
  const id = order.sales_order_id;
  const [notice, setNotice] = useState<string | null>(null);
  const [delivering, setDelivering] = useState(false);
  const [returning, setReturning] = useState<Delivery | null>(null);
  const can = useCan();
  const base = useBaseCurrency();
  const deliveries = useQuery({
    queryKey: salesOrderKeys.deliveries(tenant, id),
    staleTime: stale.feed,
    queryFn: ({ signal }) => listOrderDeliveries(id, { signal }),
  });

  const refresh = () =>
    client.invalidateQueries({ queryKey: salesOrderKeys.root(tenant) });

  const confirm = useSalesCommand({
    prefix: "so-confirm",
    run: (key) => confirmSalesOrder(order, key),
    fallback: "The order could not be confirmed. Nothing was changed.",
    onDone: async (result) => {
      await refresh();
      setNotice(confirmedSentence(result, order.currency));
    },
  });
  const invoice = useSalesCommand({
    prefix: "so-invoice",
    run: (key) => draftInvoiceFromOrder(order, key),
    fallback: "The invoice could not be drafted. Nothing was recorded.",
    success: "Draft invoice created",
    onDone: async (headerId) => {
      await Promise.all([refresh(), invalidateMoneyInWrites(client, tenant)]);
      if (headerId) router.push(`/money/invoices/${headerId}` as never);
    },
  });
  const cancel = useSalesCommand({
    prefix: "so-cancel",
    run: (key) => cancelSalesOrder(order, key),
    fallback: "The order could not be cancelled. Nothing was changed.",
    success: "Order cancelled",
    onDone: refresh,
  });
  const close = useSalesCommand({
    prefix: "so-close",
    run: (key) => closeSalesOrder(order, key),
    fallback: "The order could not be closed. Nothing was changed.",
    success: "Order closed",
    onDone: refresh,
  });

  const commands = [confirm, invoice, cancel, close];
  const busy = commands.some((c) => c.pending);
  const error = commands.find((c) => c.error)?.error;
  const actions = orderActions(order.lifecycle, order.lines);
  const edit = actions.edit && can("sales.order.update");
  const deliver = actions.deliver && can("sales.delivery.record");
  const returnable = canReturn(order.lifecycle) && can("sales.delivery.return");
  const customer = order.customer_name ?? "Customer";
  const name = order.order_number
    ? `Order ${order.order_number}`
    : "Draft order";
  const start = (command: (typeof commands)[number]) => {
    setNotice(null);
    commands.forEach((c) => c.clear());
    command.start();
  };
  // One primary action: the next step of the order.
  const primary = actions.confirm ? "confirm" : deliver ? "deliver" : "invoice";

  return (
    <ScreenShell
      title={name}
      scroll={false}
      bleed
      headerActions={[
        {
          icon: "refresh",
          label: "Refresh",
          onPress: () => {
            onReload();
            void deliveries.refetch();
          },
        },
      ]}
    >
      {notice || error ? (
        <View style={{ paddingHorizontal: 16, gap: 8 }}>
          {notice ? <Notice tone="info">{notice}</Notice> : null}
          {error ? <Notice tone="warning">{error}</Notice> : null}
        </View>
      ) : null}
      <NativeHost>
        <NativeForm>
          <NativeSection title="Summary">
            <NativeRow
              title="Customer"
              value={customer}
              onPress={() =>
                router.push(
                  `/contacts/${encodeURIComponent(order.party_id)}` as never,
                )
              }
            />
            <NativeRow
              title="Status"
              value={LIFECYCLE_WORDS[order.lifecycle]}
            />
            <NativeRow title="Delivery" value={deliveryProgress(order)} />
            <NativeRow title="Order date" value={shortDate(order.order_date)} />
            {order.requested_date ? (
              <NativeRow
                title="Delivery wanted by"
                value={shortDate(order.requested_date)}
              />
            ) : null}
            {order.order_ref ? (
              <NativeRow title="Customer's reference" value={order.order_ref} />
            ) : null}
            {order.warehouse_name ? (
              <NativeRow
                title="Warehouse"
                value={`${order.warehouse_name}${order.reserve_stock ? " · stock reserved" : ""}`}
              />
            ) : null}
            {order.memo ? (
              <NativeRow title="Memo" subtitle={order.memo} />
            ) : null}
            <NativeRow
              title="Order total"
              amount={formatMoney(order.ordered_total, order.currency)}
            />
          </NativeSection>

          {actions.confirm ||
          edit ||
          deliver ||
          actions.invoice ||
          actions.close ||
          actions.cancel ? (
            <NativeSection>
              {actions.confirm ? (
                <NativeButton
                  label="Confirm order"
                  disabled={busy}
                  onPress={() =>
                    confirmFirst(
                      "Confirm this order? It gets a number and can no longer be edited.",
                      "Confirm order",
                      () => start(confirm),
                    )
                  }
                />
              ) : null}
              {deliver ? (
                <NativeButton
                  label="Deliver goods"
                  disabled={busy}
                  onPress={() => {
                    setNotice(null);
                    setDelivering(true);
                  }}
                />
              ) : null}
              {actions.invoice ? (
                <NativeButton
                  label="Draft invoice"
                  variant={primary === "invoice" ? "primary" : "secondary"}
                  disabled={busy}
                  onPress={() => start(invoice)}
                />
              ) : null}
              {edit ? (
                <NativeButton
                  label="Edit order"
                  variant="secondary"
                  disabled={busy}
                  onPress={() =>
                    router.push(`/sales/orders/new?edit=${id}` as never)
                  }
                />
              ) : null}
              {actions.close ? (
                <NativeButton
                  label={actions.close}
                  variant="secondary"
                  disabled={busy}
                  onPress={() =>
                    confirmFirst(
                      closeConsequence(order.lines),
                      actions.close!,
                      () => start(close),
                      { keep: "Keep order open", destructive: true },
                    )
                  }
                />
              ) : null}
              {actions.cancel ? (
                <NativeButton
                  label="Cancel order"
                  variant="plain"
                  disabled={busy}
                  onPress={() =>
                    confirmFirst(
                      "Cancel this order? It cannot be reopened.",
                      "Cancel order",
                      () => start(cancel),
                      { keep: "Keep order", destructive: true },
                    )
                  }
                />
              ) : null}
            </NativeSection>
          ) : null}

          <NativeSection title="Lines">
            {order.lines.length === 0 ? (
              <NativeRow title="This order has no lines" />
            ) : (
              order.lines.map((line) => (
                <NativeRow
                  key={line.sales_line_id}
                  title={line.description}
                  subtitle={lineQuantities(line)}
                  amount={formatMoney(line.extended_amount, order.currency)}
                />
              ))
            )}
          </NativeSection>

          <NativeSection title="Deliveries and returns">
            {deliveries.isPending ? (
              <NativeRow title="Loading" />
            ) : deliveries.isError ? (
              <NativeRow
                title="Couldn’t load deliveries"
                value="Try again"
                onPress={() => void deliveries.refetch()}
              />
            ) : deliveries.data.length === 0 ? (
              <NativeRow title="No deliveries yet" />
            ) : (
              deliveries.data.map((delivery) => {
                const corrects = deliveries.data.find(
                  (d) => d.delivery_id === delivery.returns_delivery_id,
                );
                const back = returnable && delivery.doc_kind === "DELIVERY";
                return (
                  <NativeRow
                    key={delivery.delivery_id}
                    title={`${delivery.doc_kind === "RETURN" ? "Return" : "Delivery"} ${delivery.delivery_ref}`}
                    subtitle={[
                      shortDate(delivery.delivery_date),
                      delivery.warehouse_name,
                      `${delivery.line_count} ${delivery.line_count === 1 ? "line" : "lines"}`,
                      corrects ? `Corrects ${corrects.delivery_ref}` : null,
                      hasQuantity(delivery.total_value ?? "") && base
                        ? `${delivery.doc_kind === "RETURN" ? "Cost reversed" : "Cost"} ${formatMoney(delivery.total_value, base)}`
                        : null,
                    ]
                      .filter(Boolean)
                      .join(" · ")}
                    value={back ? "Return goods" : undefined}
                    onPress={
                      back
                        ? () => {
                            setNotice(null);
                            setReturning(delivery);
                          }
                        : undefined
                    }
                  />
                );
              })
            )}
          </NativeSection>
        </NativeForm>
      </NativeHost>
      {delivering ? (
        <DeliverSheet
          order={order}
          onClose={() => setDelivering(false)}
          onDone={setNotice}
        />
      ) : null}
      {returning ? (
        <ReturnSheet
          delivery={returning}
          onClose={() => setReturning(null)}
          onDone={setNotice}
        />
      ) : null}
    </ScreenShell>
  );
}
