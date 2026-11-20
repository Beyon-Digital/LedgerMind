//! What "Bill from purchase order" reads: the order, its lines with what is
//! received and not yet billed, and the account goods received not invoiced
//! (GRNI) for the book, so the lines of a new bill can be filled in. Nothing is
//! guessed: a line whose goods were not booked to GRNI, or a workspace with no
//! GRNI account, leaves the account for the person to choose.

import { type CallOptions } from "@finops/api-client";

import { getStockDefaults } from "../inventory/stockApi";
import { accountChoice, type AccountChoice } from "../items/StockTracking";
import { orderBillLines, type OrderBillLine } from "./matchModel";
import {
  getPurchaseOrder,
  listPoLines,
  listPurchaseOrders,
  type PurchaseOrderRow,
} from "./purchasesApi";
import type { PoLifecycle } from "./purchasesApi";

export interface OrderForBill {
  order: PurchaseOrderRow;
  /** Received and not yet billed, in order-line order. Empty once everything
   * received has been billed. */
  lines: OrderBillLine[];
  /** The account goods received not invoiced posts to, or `null`. */
  grni: AccountChoice | null;
}

export async function loadOrderForBill(
  poId: string,
  bookId: string | null,
  options: CallOptions = {},
): Promise<OrderForBill> {
  const [order, lines, defaults] = await Promise.all([
    getPurchaseOrder(poId, options),
    listPoLines(poId, options),
    bookId ? getStockDefaults(bookId, options) : Promise.resolve(null),
  ]);
  if (!order) throw new Error("That order could not be found. It may belong to another workspace.");
  return {
    order,
    lines: orderBillLines(lines),
    grni: accountChoice(defaults?.accounts.grni),
  };
}

/** The lifecycles a bill can be raised for: goods have arrived. */
export const BILLABLE_LIFECYCLES: readonly PoLifecycle[] = [
  "PARTIALLY_RECEIVED",
  "RECEIVED",
  "CLOSED",
];

/** Orders with goods received, newest first, across the three lifecycles. */
export async function listBillableOrders(options: CallOptions = {}): Promise<PurchaseOrderRow[]> {
  const pages = await Promise.all(
    BILLABLE_LIFECYCLES.map((lifecycle) => listPurchaseOrders({ lifecycle, limit: 100 }, options)),
  );
  return pages
    .flatMap((page) => page.items)
    .sort((a, b) => (a.created_at < b.created_at ? 1 : a.created_at > b.created_at ? -1 : 0));
}
