/** Where the purchases list lives. `/app/tools/procurement` redirects here. */
export const PURCHASES_PATH = "/app/tools/purchases";

/** The page of one purchase order. */
export function orderPath(poId: string): string {
  return `${PURCHASES_PATH}/${encodeURIComponent(poId)}`;
}

/** Where a vendor bill is entered. `?po=<order id>` raises it from an order. */
export const NEW_BILL_PATH = "/app/money/bills/new";
