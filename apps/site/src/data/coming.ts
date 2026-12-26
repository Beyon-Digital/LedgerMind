/**
 * Features that are being built and are not in the product yet. Pages show
 * these with a "Coming" label. When one ships, move its line into the page's
 * own copy and delete it here.
 */
export const coming = {
  firms: [
    "A client list for the whole firm",
    "One inbox across every client",
    "Custom roles",
    "A firm pool of AI credits",
  ],
  books: ["Invoices by email and as PDF", "Payment runs with bank files", "Payroll"],
  tax: ["GST returns prepared from the books", "TDS"],
} as const;

/** The mobile app builds for iOS and Android but is not in either store yet. */
export const MOBILE_IN_STORES = false;
