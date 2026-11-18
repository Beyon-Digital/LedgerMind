//! "Print or save as PDF" for an issued invoice. This opens the browser's
//! print dialog; the scoped stylesheet leaves only the invoice on the page,
//! and "Save as PDF" is the browser's own destination. LedgerMind does not
//! generate or store a PDF.

import { Button } from "@finops/ui/primitives";

import "./invoice-print.css";

export function PrintInvoiceButton(): React.JSX.Element {
  return <Button onClick={() => window.print()}>Print or save as PDF</Button>;
}
