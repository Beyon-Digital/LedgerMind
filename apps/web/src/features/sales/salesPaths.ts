/** Where the sales orders list lives. */
export const SALES_PATH = "/app/tools/sales";

/** The page of one sales order. */
export function salesOrderPath(orderId: string): string {
  return `${SALES_PATH}/${encodeURIComponent(orderId)}`;
}

/** The page of one invoice (a draft opens its review step from there). */
export function invoicePath(headerId: string): string {
  return `/app/money/invoices/${encodeURIComponent(headerId)}`;
}
