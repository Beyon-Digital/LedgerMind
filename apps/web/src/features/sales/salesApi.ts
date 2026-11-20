//! Typed calls for sales orders, deliveries and the delivery of an issued
//! invoice (inventory spec S9): the order, delivery and invoice-fulfilment reads
//! and the commands behind them. Like the rest of the suite client, each command
//! sends the flat payload the server decodes, and money and quantities stay exact
//! decimal text end to end.

import {
  ApiError,
  type CallOptions,
  type ExecutionResult,
  type JsonRecord,
} from "@finops/api-client";
import type { PickerItem } from "@finops/ui/primitives";

import { OutcomeUnknownError } from "../inventory/errors";
import {
  command,
  failureMessage,
  read,
  readPage,
  resultOf,
  searchParties,
  succeeded,
  suiteKeys,
  type Page,
} from "../suite/api";

export type SalesLifecycle =
  | "DRAFT"
  | "CONFIRMED"
  | "PARTIALLY_DELIVERED"
  | "DELIVERED"
  | "CLOSED"
  | "CANCELLED";

/** One row of `sales/list_orders`. */
export interface SalesOrderRow {
  sales_order_id: string;
  /** `SO-000001`, given when the order is confirmed; `null` for a draft. */
  order_number: string | null;
  order_ref: string | null;
  party_id: string;
  /** `null` only when the order names a party this workspace cannot see. */
  customer_name: string | null;
  currency: string;
  /** A calendar date, `YYYY-MM-DD`. */
  order_date: string;
  requested_date: string | null;
  lifecycle: SalesLifecycle;
  reserve_stock: boolean;
  warehouse_id: string | null;
  warehouse_name: string | null;
  book_id: string;
  /** Exact money text with four decimals, before tax. */
  ordered_total: string;
  memo: string | null;
  line_count: number;
  /** Lines the customer holds with nothing left to wait for. */
  lines_delivered: number;
  confirmed_at: string | null;
  closed_at: string | null;
  row_version: number;
  created_at: string;
}

/** One row of `sales/get_order`'s `lines`: exact quantities (no trailing zeros),
 * money to four places. */
export interface SalesLineRow {
  sales_line_id: string;
  seq: number;
  catalog_item_id: string | null;
  item_sku: string | null;
  item_name: string | null;
  stock_linked: boolean;
  /** The stock item the line is delivered from, frozen when the order is
   * confirmed. `null` for a draft and for a line that is not tracked in stock. */
  inv_item_id: string | null;
  description: string;
  uom_code: string | null;
  ordered_qty: string;
  base_qty_per_uom: string | null;
  unit_price: string;
  discount_percent: string;
  tax_code: string | null;
  extended_amount: string;
  delivered_qty: string;
  returned_qty: string;
  cancelled_qty: string;
  /** Delivered less returned: what the customer holds. */
  net_delivered: string;
  /** What can still be delivered. */
  outstanding: string;
  reservation_id: string | null;
  reservation_state: string | null;
  /** Stock still reserved for the line. */
  reserved_qty: string;
  /** What live (draft and issued) invoices already bill. */
  invoiced_qty: string;
  /** What the customer holds that no live invoice bills yet. */
  invoiceable_qty: string;
}

export interface SalesOrderDetail extends SalesOrderRow {
  lines: SalesLineRow[];
}

export type DeliveryKind = "DELIVERY" | "RETURN";

/** One row of `sales/list_deliveries`. A delivery of an invoice names the
 * invoice and has no order. */
export interface DeliveryRow {
  delivery_id: string;
  doc_kind: DeliveryKind;
  source_kind: "SALES_ORDER" | "INVOICE";
  sales_order_id: string | null;
  order_number: string | null;
  header_id: string | null;
  invoice_number: string | null;
  customer_name: string | null;
  /** The delivery a return corrects. */
  returns_delivery_id: string | null;
  delivery_ref: string;
  delivery_date: string;
  warehouse_id: string;
  warehouse_name: string | null;
  book_id: string;
  line_count: number;
  /** Exact money text: the value that left (or came back). */
  total_value: string;
  created_at: string;
}

/** One line of `sales/get_delivery`. */
export interface DeliveryLineRow {
  delivery_line_id: string;
  seq: number;
  sales_line_id: string | null;
  order_line_seq: number | null;
  description: string | null;
  uom_code: string | null;
  item_sku: string | null;
  item_name: string | null;
  inv_item_id: string | null;
  location_code: string | null;
  location_id: string | null;
  qty: string;
  base_qty: string | null;
  /** Money text for a stock line; `null` for a line delivered as quantity only. */
  value: string | null;
  returns_delivery_line_id: string | null;
  /** What later returns took back. */
  returned_qty: string;
  returned_value: string;
}

export interface DeliveryDetail extends DeliveryRow {
  lines: DeliveryLineRow[];
}

export type FulfilmentState = "NOT_STARTED" | "PARTIAL" | "FULFILLED" | "CANCELLED";

/** One stock line of an issued invoice, from `sales/invoice_fulfilment`. */
export interface InvoiceStockLine {
  line_id: string;
  ordinal: number;
  description: string;
  uom_code: string | null;
  item_sku: string | null;
  item_name: string | null;
  quantity: string;
  /** Delivered so far, gross of returns. */
  delivered_qty: string;
  returned_qty: string;
  to_deliver: string;
}

/** `sales/invoice_fulfilment`: where delivering an issued invoice stands. */
export interface InvoiceFulfilment {
  header_id: string;
  state: FulfilmentState;
  /** The version a fulfil call must carry. */
  fulfillment_version: number;
  quantity_ordered: string;
  quantity_fulfilled: string;
  invoice_status: string;
  book_id: string | null;
  invoice_number: string | null;
  lines: InvoiceStockLine[];
}

export const salesKeys = {
  root: () => [...suiteKeys.root(), "sales"] as const,
  orders: (filters: { lifecycle: string; customerId: string }) =>
    [...salesKeys.root(), "orders", filters.lifecycle, filters.customerId] as const,
  order: (orderId: string) => [...salesKeys.root(), "order", orderId] as const,
  deliveries: (ownerId: string) => [...salesKeys.root(), "deliveries", ownerId] as const,
  delivery: (deliveryId: string) => [...salesKeys.root(), "delivery", deliveryId] as const,
  invoice: (headerId: string) => [...salesKeys.root(), "invoice-fulfilment", headerId] as const,
};

/** Customers by name, for a picker. */
export async function searchCustomers(
  query: string,
  options: CallOptions = {},
): Promise<PickerItem[]> {
  const page = await searchParties({ role: "CUSTOMER", q: query || undefined, limit: 25 }, options);
  return page.items.map((party) => ({
    id: party.party_id,
    label: party.display_name,
    detail: party.email ?? undefined,
  }));
}

export function listSalesOrders(
  params: {
    lifecycle?: SalesLifecycle;
    party_id?: string;
    q?: string;
    limit?: number;
    cursor?: string;
  } = {},
  options: CallOptions = {},
): Promise<Page<SalesOrderRow>> {
  return readPage<SalesOrderRow>("sales", "list_orders", params, options);
}

/** One order with its lines, or `null` when it is not this workspace's. */
export async function getSalesOrder(
  orderId: string,
  options: CallOptions = {},
): Promise<SalesOrderDetail | null> {
  try {
    return await read<SalesOrderDetail>("sales", "get_order", { sales_order_id: orderId }, options);
  } catch (reason) {
    if (reason instanceof ApiError && reason.status === 404) return null;
    throw reason;
  }
}

/** The deliveries and returns of one owner: a sales order or an invoice. */
export async function listDeliveries(
  owner: { sales_order_id: string } | { header_id: string },
  options: CallOptions = {},
): Promise<DeliveryRow[]> {
  const page = await readPage<DeliveryRow>(
    "sales",
    "list_deliveries",
    { ...owner, limit: 200 },
    options,
  );
  return page.items;
}

export async function getDelivery(
  deliveryId: string,
  options: CallOptions = {},
): Promise<DeliveryDetail | null> {
  try {
    return await read<DeliveryDetail>(
      "sales",
      "get_delivery",
      { delivery_id: deliveryId },
      options,
    );
  } catch (reason) {
    if (reason instanceof ApiError && reason.status === 404) return null;
    throw reason;
  }
}

/** Where delivering an issued invoice stands, or `null` for an invoice with no
 * fulfilment (a draft, or one that is not this workspace's). */
export async function getInvoiceFulfilment(
  headerId: string,
  options: CallOptions = {},
): Promise<InvoiceFulfilment | null> {
  try {
    return await read<InvoiceFulfilment>(
      "sales",
      "invoice_fulfilment",
      { header_id: headerId },
      options,
    );
  } catch (reason) {
    if (reason instanceof ApiError && reason.status === 404) return null;
    throw reason;
  }
}

/** A sales command. When it could not be delivered or answered and its recorded
 * outcome could not be read either (a lost connection or a server error),
 * whether it was recorded is not known, which is not a refusal: the caller keeps
 * its idempotency key so that submitting again cannot record it twice. A refusal
 * the server recorded, or a request it rejected, is final. */
async function run(
  operation: string,
  payload: JsonRecord,
  key: string,
  bookId?: string | null,
): Promise<Record<string, unknown>> {
  let result: ExecutionResult;
  try {
    result = await command(operation, payload, key, {}, bookId);
  } catch (reason) {
    const rejected = reason instanceof ApiError && reason.status >= 400 && reason.status < 500;
    throw rejected ? reason : new OutcomeUnknownError(reason);
  }
  if (!succeeded(result)) throw new Error(failureMessage(result));
  return resultOf(result);
}

export type SalesLineInput = {
  catalog_item_id: string | null;
  description: string;
  uom_code: string | null;
  /** Exact decimal text, up to eight places. */
  ordered_qty: string;
  /** Exact decimal text, up to eight places. */
  unit_price: string;
  /** Percent from 0 to 100, up to six places. */
  discount_percent: string;
  tax_code: string | null;
};

export interface SalesOrderInput {
  book_id: string;
  party_id: string;
  order_ref: string | null;
  order_date: string;
  requested_date: string | null;
  warehouse_id: string | null;
  reserve_stock: boolean;
  memo: string | null;
  lines: SalesLineInput[];
}

/** `sales.order.create`: a draft order in the books' own currency. The same
 * attempt key returns the order that already exists, so a retry converges. */
export async function createSalesOrder(
  input: SalesOrderInput,
  attemptKey: string,
): Promise<{ sales_order_id: string }> {
  const out = await run("sales.order.create", { ...input }, attemptKey, input.book_id);
  const order = (out.order ?? {}) as Record<string, unknown>;
  return { sales_order_id: String(order.sales_order_id ?? "") };
}

/** `sales.order.update`: replaces a draft's terms and lines at the version the
 * caller read. */
export async function updateSalesOrder(
  input: SalesOrderInput & { sales_order_id: string; expected_version: number },
  attemptKey: string,
): Promise<void> {
  await run("sales.order.update", { ...input }, attemptKey, input.book_id);
}

/** The customer's credit position when it passes their limit. A warning, never
 * a refusal. */
export interface CreditWarning {
  credit_limit: string;
  open_receivables: string;
  open_orders: string;
  exposure: string;
}

export interface ConfirmResult {
  orderNumber: string | null;
  creditWarning: CreditWarning | null;
  /** How many stock lines were reserved. */
  reserved: number;
}

/** `sales.order.confirm`: numbers the order, freezes its stock links and
 * reserves stock when the order asks for it. */
export async function confirmSalesOrder(
  input: { sales_order_id: string; expected_version: number },
  attemptKey: string,
): Promise<ConfirmResult> {
  const out = await run("sales.order.confirm", { ...input }, attemptKey);
  const order = (out.order ?? {}) as Record<string, unknown>;
  const warning = out.credit_warning;
  return {
    orderNumber: typeof order.order_number === "string" ? order.order_number : null,
    creditWarning: warning && typeof warning === "object" ? (warning as CreditWarning) : null,
    reserved: Array.isArray(out.reservations) ? out.reservations.length : 0,
  };
}

/** `sales.order.cancel`: ends a draft, or a confirmed order the customer holds
 * nothing of. */
export async function cancelSalesOrder(
  input: { sales_order_id: string; expected_version: number },
  attemptKey: string,
): Promise<void> {
  await run("sales.order.cancel", { ...input, reason: null }, attemptKey);
}

/** `sales.order.close`: ends a part-delivered or delivered order; what is still
 * outstanding is cancelled and its reservations are released. */
export async function closeSalesOrder(
  input: { sales_order_id: string; expected_version: number },
  attemptKey: string,
): Promise<void> {
  await run("sales.order.close", { ...input, reason: null }, attemptKey);
}

export interface DeliverInput {
  sales_order_id: string;
  book_id: string;
  /** The person's own reference; `null` numbers the delivery after its order. */
  delivery_ref: string | null;
  delivery_date: string;
  warehouse_id: string;
  /** Free a reservation held at another place, in the same action. */
  release_reservations: boolean;
  lines: { sales_line_id: string; qty: string; location_id: string | null }[];
}

/** What the server did with a delivery or a return. */
export interface DeliveryResult {
  deliveryRef: string;
  /** Lines written. */
  lines: number;
  /** The value that left (or came back): the sum of the stock lines' values, as
   * money text; `null` when no line was tracked in stock. */
  values: string[];
  /** Reservations released in the same action. */
  released: number;
  /** This command had been recorded before; nothing was added. */
  deduplicated: boolean;
}

function deliveryResult(out: Record<string, unknown>): DeliveryResult {
  const delivery = (out.delivery ?? {}) as Record<string, unknown>;
  const lines = Array.isArray(out.lines) ? (out.lines as Record<string, unknown>[]) : [];
  return {
    deliveryRef: String(delivery.delivery_ref ?? ""),
    lines: lines.length,
    values: lines.flatMap((line) => (typeof line.value === "string" ? [line.value] : [])),
    released: Array.isArray(out.released) ? out.released.length : 0,
    deduplicated: out.deduplicated === true,
  };
}

/** `sales.delivery.record`: issues each stock line from the warehouse at cost,
 * posts cost of goods sold dated the delivery date and advances the order, in one
 * transaction. */
export async function recordDelivery(
  input: DeliverInput,
  attemptKey: string,
): Promise<DeliveryResult> {
  return deliveryResult(
    await run("sales.delivery.record", { ...input }, attemptKey, input.book_id),
  );
}

export interface ReturnInput {
  delivery_id: string;
  book_id: string;
  delivery_ref: string | null;
  return_date: string;
  lines: { delivery_line_id: string; qty: string }[];
}

/** `sales.delivery.return`: takes part or all of a delivery back into the place
 * it left, at the value it left with. */
export async function returnDelivery(
  input: ReturnInput,
  attemptKey: string,
): Promise<DeliveryResult> {
  return deliveryResult(
    await run("sales.delivery.return", { ...input }, attemptKey, input.book_id),
  );
}

/** `sales.order.invoice`: one draft invoice for what was delivered and is not yet
 * invoiced. Returns the draft's header id. */
export async function draftInvoiceFromOrder(
  salesOrderId: string,
  attemptKey: string,
): Promise<{ header_id: string; deduplicated: boolean }> {
  const out = await run("sales.order.invoice", { sales_order_id: salesOrderId }, attemptKey);
  return { header_id: String(out.header_id ?? ""), deduplicated: out.deduplicated === true };
}

export interface FulfilInput {
  header_id: string;
  expected_fulfillment_version: number;
  /** The state the deliveries lead to; the server refuses any other. */
  state: "PARTIAL" | "FULFILLED";
  warehouse_id: string;
  location_id: string | null;
  delivery_date: string;
  book_id: string | null;
  lines: { line_id: string; qty: string }[];
}

/** `commercial.document.fulfill` on an issued invoice with stock lines: issues the
 * named lines from the warehouse and derives the fulfilment state. */
export async function fulfilInvoice(
  input: FulfilInput,
  attemptKey: string,
): Promise<DeliveryResult> {
  return deliveryResult(
    await run(
      "commercial.document.fulfill",
      { ...input, quantity_fulfilled: "0" },
      attemptKey,
      input.book_id,
    ),
  );
}
