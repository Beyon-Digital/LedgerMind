//! Sales on the phone: quotes, sales orders, payments received and credit
//! notes. The rules follow the web screens (`features/lists`, `features/sales`
//! and the credit choice of `features/money-in`). Money and quantities stay the
//! server's exact text; nothing here converts or adds them.

import {
  ApiError,
  financeV2Api,
  requestJson,
  unwrapV2Read,
  type CallOptions,
  type JsonRecord,
  type JsonValue,
  type SortParams,
} from "@finops/api-client";

import {
  listWithStatus,
  statusTotals,
  type DisplayStatus,
  type DocumentKind,
  type Page,
  type StatusDocument,
  type StatusTotal,
} from "./standard";
import { workspaceKeys } from "./query";
import {
  Refused,
  CHANGED_AFTER_RECORDING,
  changedAfterRecording,
  answered,
} from "./attempt-key";

// ---------------------------------------------------------------------------
// Reads
// ---------------------------------------------------------------------------

type Params = Record<string, string | number | null | undefined>;

async function read<T>(
  path: string,
  params: Params,
  options: CallOptions = {},
): Promise<T> {
  const qs = new URLSearchParams();
  for (const [key, value] of Object.entries(params)) {
    if (value !== null && value !== undefined && value !== "")
      qs.set(key, String(value));
  }
  const suffix = qs.size ? `?${qs.toString()}` : "";
  return unwrapV2Read<T>(
    await requestJson<JsonValue>(
      `/api/v2/finance/reads/${path}${suffix}`,
      {},
      options,
    ),
  );
}

async function readList<T>(
  path: string,
  params: Params,
  options: CallOptions = {},
): Promise<Page<T>> {
  const body = await read<{ items?: T[]; next_cursor?: string | null }>(
    path,
    params,
    options,
  );
  // An answer without items is not an empty list: say it could not be read.
  if (!body || !Array.isArray(body.items))
    throw new Error("The server did not send a list.");
  return { items: body.items, next_cursor: body.next_cursor ?? null };
}

/** A record read that answers `null` when it is not there. */
async function readOne<T>(
  path: string,
  params: Params,
  options: CallOptions = {},
): Promise<T | null> {
  try {
    return await read<T | null>(path, params, options);
  } catch (reason) {
    if (reason instanceof ApiError && reason.status === 404) return null;
    throw reason;
  }
}

export type SalesDocumentKind = "QUOTE" | "CREDIT_NOTE";

// The shared list reads take any document kind; their type names only the two
// the first screens used.
export const listSalesDocuments = (
  kind: SalesDocumentKind | "INVOICE",
  filter: {
    bucket?: DisplayStatus | null;
    q?: string;
    cursor?: string | null;
  } & SortParams,
  bookId: string | null,
  options: CallOptions = {},
): Promise<Page<StatusDocument>> =>
  listWithStatus({ ...filter, kind: kind as DocumentKind }, bookId, options);

export const salesStatusTotals = (
  kind: SalesDocumentKind,
  bookId: string | null,
  options: CallOptions = {},
): Promise<StatusTotal[]> =>
  statusTotals(kind as DocumentKind, bookId, options);

const MAX_INVOICE_PAGES = 10;

/** Only an issued invoice can be credited. */
export async function listCreditableInvoices(
  bookId: string | null,
  options: CallOptions = {},
): Promise<StatusDocument[]> {
  const invoices: StatusDocument[] = [];
  let cursor: string | null = null;
  for (let page = 0; page < MAX_INVOICE_PAGES; page++) {
    const next: Page<StatusDocument> = await listSalesDocuments(
      "INVOICE",
      { cursor },
      bookId,
      options,
    );
    invoices.push(...next.items.filter((row) => row.status === "ISSUED"));
    if (!next.next_cursor) break;
    cursor = next.next_cursor;
  }
  return invoices;
}

export interface ReceivedPayment {
  payment_id: string;
  payment_date: string;
  party_id: string | null;
  party_name: string | null;
  amount: string;
  currency: string;
  method: string | null;
  reference: string | null;
  status: "RECORDED" | "REVERSED";
}

export const listPaymentsReceived = (
  filter: { q?: string; cursor?: string | null },
  options: CallOptions = {},
): Promise<Page<ReceivedPayment>> =>
  readList<ReceivedPayment>(
    "settlements/list_payments",
    {
      direction: "RECEIVED",
      q: filter.q?.trim(),
      cursor: filter.cursor,
      limit: 50,
    },
    options,
  );

/** The invoice an issued quote was converted into, or `null`. */
export const getQuoteConversion = (
  headerId: string,
  options: CallOptions = {},
): Promise<{ invoice_header_id: string } | null> =>
  readOne(
    "receivables/get_conversion_by_quote",
    { quote_header_id: headerId },
    options,
  );

// ---------------------------------------------------------------------------
// Sales orders
// ---------------------------------------------------------------------------

export type SalesLifecycle =
  | "DRAFT"
  | "CONFIRMED"
  | "PARTIALLY_DELIVERED"
  | "DELIVERED"
  | "CLOSED"
  | "CANCELLED";

export interface SalesOrder {
  sales_order_id: string;
  order_number: string | null;
  order_ref: string | null;
  party_id: string;
  customer_name: string | null;
  currency: string;
  order_date: string;
  requested_date: string | null;
  lifecycle: SalesLifecycle;
  reserve_stock: boolean;
  warehouse_id: string | null;
  warehouse_name: string | null;
  book_id: string;
  ordered_total: string;
  memo: string | null;
  line_count: number;
  lines_delivered: number;
  row_version: number;
}

export interface SalesLine {
  sales_line_id: string;
  catalog_item_id: string | null;
  item_name: string | null;
  stock_linked: boolean;
  /** The stock item the line is delivered from; `null` when not in stock. */
  inv_item_id: string | null;
  discount_percent: string;
  tax_code: string | null;
  reservation_state: string | null;
  reserved_qty: string;
  description: string;
  uom_code: string | null;
  ordered_qty: string;
  unit_price: string;
  extended_amount: string;
  delivered_qty: string;
  returned_qty: string;
  cancelled_qty: string;
  net_delivered: string;
  outstanding: string;
  invoiced_qty: string;
  invoiceable_qty: string;
}

export interface SalesOrderDetail extends SalesOrder {
  lines: SalesLine[];
}

export interface Delivery {
  delivery_id: string;
  doc_kind: "DELIVERY" | "RETURN";
  delivery_ref: string;
  delivery_date: string;
  warehouse_name: string | null;
  line_count: number;
  book_id: string;
  /** The delivery a return corrects. */
  returns_delivery_id: string | null;
  /** Exact money text: the cost that left (or came back). */
  total_value: string;
}

export interface DeliveryLine {
  delivery_line_id: string;
  description: string | null;
  item_name: string | null;
  uom_code: string | null;
  qty: string;
  /** What later returns took back. */
  returned_qty: string;
}

export const listSalesOrders = (
  filter: {
    lifecycle?: SalesLifecycle | null;
    partyId?: string | null;
    q?: string;
    cursor?: string | null;
  },
  options: CallOptions = {},
): Promise<Page<SalesOrder>> =>
  readList<SalesOrder>(
    "sales/list_orders",
    {
      lifecycle: filter.lifecycle,
      party_id: filter.partyId,
      q: filter.q?.trim(),
      cursor: filter.cursor,
      limit: 50,
    },
    options,
  );

export const getSalesOrder = (
  orderId: string,
  options: CallOptions = {},
): Promise<SalesOrderDetail | null> =>
  readOne("sales/get_order", { sales_order_id: orderId }, options);

export const listOrderDeliveries = async (
  orderId: string,
  options: CallOptions = {},
): Promise<Delivery[]> =>
  (
    await readList<Delivery>(
      "sales/list_deliveries",
      { sales_order_id: orderId, limit: 200 },
      options,
    )
  ).items;

export const getDelivery = (
  deliveryId: string,
  options: CallOptions = {},
): Promise<(Delivery & { lines: DeliveryLine[] }) | null> =>
  readOne("sales/get_delivery", { delivery_id: deliveryId }, options);

export const salesOrderKeys = {
  root: (tenant: string) =>
    [...workspaceKeys.tenant(tenant), "sales-orders"] as const,
  list: (tenant: string, ...filter: string[]) =>
    [...salesOrderKeys.root(tenant), "list", ...filter] as const,
  order: (tenant: string, id: string) =>
    [...salesOrderKeys.root(tenant), "order", id] as const,
  deliveries: (tenant: string, id: string) =>
    [...salesOrderKeys.root(tenant), "deliveries", id] as const,
  delivery: (tenant: string, id: string) =>
    [...salesOrderKeys.root(tenant), "delivery", id] as const,
};

export const LIFECYCLE_WORDS: Record<SalesLifecycle, string> = {
  DRAFT: "Draft",
  CONFIRMED: "Confirmed",
  PARTIALLY_DELIVERED: "Part delivered",
  DELIVERED: "Delivered",
  CLOSED: "Closed",
  CANCELLED: "Cancelled",
};

export function deliveryProgress(
  order: Pick<SalesOrder, "lifecycle" | "line_count" | "lines_delivered">,
): string {
  if (order.lifecycle === "DRAFT") return "Not confirmed";
  if (order.lifecycle === "CANCELLED") return "Nothing delivered";
  const { line_count: total, lines_delivered: delivered } = order;
  if (delivered <= 0) return "Nothing delivered yet";
  if (delivered >= total)
    return total === 1 ? "Delivered" : `All ${total} lines delivered`;
  return `${delivered} of ${total} ${total === 1 ? "line" : "lines"} delivered`;
}

/** A quantity above zero, read from its exact text. */
export const hasQuantity = (text: string): boolean =>
  !text.startsWith("-") && /[1-9]/.test(text);

/** A delivery of the order can be corrected by a return: a live or closed one. */
export const canReturn = (lifecycle: SalesLifecycle): boolean =>
  lifecycle === "CONFIRMED" ||
  lifecycle === "PARTIALLY_DELIVERED" ||
  lifecycle === "DELIVERED" ||
  lifecycle === "CLOSED";

export interface OrderActions {
  confirm: boolean;
  /** A draft's terms and lines can be changed. */
  edit: boolean;
  deliver: boolean;
  invoice: boolean;
  cancel: boolean;
  close: "Close short" | "Close order" | null;
}

export function orderActions(
  lifecycle: SalesLifecycle,
  lines: readonly SalesLine[],
): OrderActions {
  const live = lifecycle === "CONFIRMED" || lifecycle === "PARTIALLY_DELIVERED";
  const holdsNothing = !lines.some((l) => hasQuantity(l.net_delivered));
  return {
    confirm: lifecycle === "DRAFT",
    edit: lifecycle === "DRAFT",
    deliver: live && lines.some((l) => hasQuantity(l.outstanding)),
    invoice:
      (live || lifecycle === "DELIVERED" || lifecycle === "CLOSED") &&
      lines.some((l) => hasQuantity(l.invoiceable_qty)),
    cancel:
      lifecycle === "DRAFT" || (lifecycle === "CONFIRMED" && holdsNothing),
    close:
      lifecycle === "PARTIALLY_DELIVERED"
        ? "Close short"
        : lifecycle === "DELIVERED"
          ? "Close order"
          : null,
  };
}

/** What closing gives up, in one line, for the confirmation. */
export function closeConsequence(lines: readonly SalesLine[]): string {
  const left = lines
    .filter((l) => hasQuantity(l.outstanding))
    .map(
      (l) =>
        `${l.outstanding}${l.uom_code ? ` ${l.uom_code}` : ""} of ${l.description}`,
    );
  return left.length
    ? `Undelivered ${left.join(", ")} will be cancelled permanently.`
    : "The order cannot be reopened.";
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

/** A recorded refusal: the next try is a new attempt with a new key. */
export class SalesRefused extends Refused {
  constructor(
    message: string,
    readonly code: string | null = null,
  ) {
    super(message);
    this.name = "SalesRefused";
  }
}

export async function runSalesCommand(
  operation: string,
  payload: JsonRecord,
  key: string,
  bookId: string | null,
): Promise<JsonRecord> {
  const answer = await financeV2Api.commandWithRecovery(
    operation,
    payload,
    key,
    bookId ? { headers: { "x-book-id": bookId } } : {},
  );
  const receipt = answer.receipt;
  if (receipt?.state !== "SUCCEEDED") {
    throw new SalesRefused(
      receipt?.error_reason ?? receipt?.error_code ?? "",
      receipt?.error_code ?? null,
    );
  }
  return (receipt.result ?? {}) as JsonRecord;
}

const text = (value: unknown): string =>
  typeof value === "string" ? value : "";

const record = (value: unknown): Record<string, unknown> =>
  value && typeof value === "object" && !Array.isArray(value)
    ? (value as Record<string, unknown>)
    : {};

type OrderVersion = Pick<
  SalesOrder,
  "sales_order_id" | "row_version" | "book_id"
>;

const versioned = (order: OrderVersion): JsonRecord => ({
  sales_order_id: order.sales_order_id,
  expected_version: order.row_version,
});

export interface ConfirmedOrder {
  orderNumber: string;
  reserved: number;
  creditWarning: { exposure: string; credit_limit: string } | null;
}

export async function confirmSalesOrder(
  order: OrderVersion,
  key: string,
): Promise<ConfirmedOrder> {
  const out = await runSalesCommand(
    "sales.order.confirm",
    versioned(order),
    key,
    order.book_id,
  );
  const warning = record(out.credit_warning);
  return {
    orderNumber: text(record(out.order).order_number),
    reserved: Array.isArray(out.reservations) ? out.reservations.length : 0,
    creditWarning: text(warning.exposure)
      ? {
          exposure: text(warning.exposure),
          credit_limit: text(warning.credit_limit),
        }
      : null,
  };
}

export async function cancelSalesOrder(
  order: OrderVersion,
  key: string,
): Promise<void> {
  await runSalesCommand(
    "sales.order.cancel",
    { ...versioned(order), reason: null },
    key,
    order.book_id,
  );
}

export async function closeSalesOrder(
  order: OrderVersion,
  key: string,
): Promise<void> {
  await runSalesCommand(
    "sales.order.close",
    { ...versioned(order), reason: null },
    key,
    order.book_id,
  );
}

/** One draft invoice for what was delivered and is not yet invoiced. */
export async function draftInvoiceFromOrder(
  order: OrderVersion,
  key: string,
): Promise<string> {
  const out = await runSalesCommand(
    "sales.order.invoice",
    { sales_order_id: order.sales_order_id },
    key,
    order.book_id,
  );
  return text(out.header_id);
}

/** One issued quote drafts one invoice; asking again returns the same one. */
export async function convertQuote(
  headerId: string,
  key: string,
  bookId: string | null,
): Promise<string> {
  const out = await runSalesCommand(
    "receivables.quote.convert",
    { quote_header_id: headerId },
    key,
    bookId,
  );
  return text(out.invoice_header_id);
}

/** A credit note for the whole invoice: leaving the lines out makes the server
 * mirror the invoice's own, so no amount is rebuilt here. */
export async function creditInvoice(
  invoice: { header_id: string; row_version: number; book_id: string | null },
  input: { reason: string; accounting_date: string },
  key: string,
): Promise<{ headerId: string; number: string }> {
  const out = await runSalesCommand(
    "commercial.document.correct",
    {
      original_header_id: invoice.header_id,
      expected_original_version: invoice.row_version,
      reason: input.reason,
      accounting_date: input.accounting_date,
      correction_kind: "CREDIT_NOTE",
      book_id: invoice.book_id,
      memo: input.reason,
      source_channel: "API",
      approval_id: null,
    },
    key,
    invoice.book_id,
  );
  return {
    headerId: text(out.correction_header_id),
    number: text(out.document_number),
  };
}

// ---------------------------------------------------------------------------
// Refusals in words
// ---------------------------------------------------------------------------

/** True when whether the command was recorded is not known: the caller keeps
 * its key, so trying again records it once. */
export const outcomeUnknown = (error: unknown): boolean => !answered(error);

const RULES: ReadonlyArray<readonly [RegExp, string]> = [
  [/capability:inventory:issue/, "Your role can’t take stock out."],
  [/capability|FORBIDDEN/, "Your role can’t do this."],
  [/APPROVAL_REQUIRED/, "This needs an approval first."],
  [/APPROVAL_STALE/, "The approval is out of date. Ask for a new one."],
  [
    /PERIOD_CLOSED/,
    "That period is closed. Reopen it in Close, or pick a later date.",
  ],
  [/VERSION_CONFLICT|version_conflict/, "This changed. Reload and try again."],
  [
    /confirm_requires_draft/,
    "Only a draft can be confirmed. Reload to see where this order stands.",
  ],
  [
    /reservation_overallocate/,
    "There is not enough unreserved stock at that warehouse to hold this order.",
  ],
  [
    /cancel_after_delivery/,
    "The customer holds goods from this order. Close it short instead.",
  ],
  [/cancel_not_allowed/, "This order can no longer be cancelled."],
  [/close_requires_delivery/, "Only an order with a delivery can be closed."],
  [/nothing_to_invoice/, "Everything delivered has been invoiced already."],
  [/order_not_invoiceable/, "Confirm the order before invoicing it."],
  [/quote_not_issued/, "Issue the quote first."],
  [/lines_required/, "Add at least one line."],
  [/too_many_lines/, "An order can have at most 500 lines."],
  [/party_not_customer/, "That party is not set up as a customer."],
  [/party_inactive/, "That customer is inactive."],
  [/warehouse_required_to_reserve/, "Choose the warehouse to reserve at."],
  [/warehouse_inactive/, "That warehouse is inactive. Choose another."],
  [
    /order_currency_not_functional/,
    "Orders are in the currency the books are kept in.",
  ],
  [/catalog_item_inactive/, "One of the items is inactive."],
  [/discount_percent_invalid|discount_overflow/, "A discount is 0 to 100."],
  [/total_overflow/, "That order total is too large."],
  [
    /uom_not_convertible/,
    "A line uses a unit its item cannot be converted from.",
  ],
  [
    /qty_not_exact_in_base_uom/,
    "A quantity comes to a part of a unit the item is counted in.",
  ],
  [/update_requires_draft/, "Only a draft can be changed. Reload to see it."],
  [
    /insufficient_available/,
    "Not enough unreserved stock there. Deliver less, or from another warehouse.",
  ],
  [
    /insufficient_physical/,
    "Not enough stock on hand there. Deliver less, or from another warehouse.",
  ],
  [
    /reservation_location_mismatch/,
    "Stock is reserved at a different place. Choose what happens to it.",
  ],
  [/order_not_deliverable/, "This order is not open for deliveries."],
  [/order_not_returnable/, "Nothing can be returned on this order now."],
  [
    /delivery_exceeds|return_exceeds/,
    "That is more than the line has left. Reload and try again.",
  ],
  [/delivery_is_a_return/, "A return cannot be returned."],
  [
    /sales_orders:(?![0-9a-f]{8}-)/i,
    "An order with this reference already exists for this customer.",
  ],
  [
    /sales_deliveries:(?![0-9a-f]{8}-)/i,
    "A document with this reference already exists.",
  ],
];

export function salesRefusal(error: unknown, fallback: string): string {
  if (outcomeUnknown(error))
    return "Couldn’t confirm this was recorded. Try again; it is recorded once.";
  if (changedAfterRecording(error)) return CHANGED_AFTER_RECORDING;
  const message = error instanceof Error ? error.message : "";
  const code =
    error instanceof SalesRefused || error instanceof ApiError
      ? (error.code ?? "")
      : "";
  const hit = RULES.find(([pattern]) => pattern.test(`${code} ${message}`));
  if (hit) return hit[1];
  // A sentence is shown as written; a machine reason is not.
  return /\s/.test(message) ? message : fallback;
}
