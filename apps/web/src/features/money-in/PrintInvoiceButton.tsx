//! "Print or save as PDF" for an issued invoice. This opens the browser's
//! print dialog; the scoped stylesheet leaves only the invoice on the page,
//! and "Save as PDF" is the browser's own destination. LedgerMind does not
//! generate or store a PDF.

import { Printer } from "@finops/ui/icons";
import { Button } from "@finops/ui/primitives";

import { HeaderAction } from "../../app/HeaderAction";
import "./invoice-print.css";

const LABEL = "Print or save as PDF";
const print = () => window.print();

export function PrintInvoiceButton({
  inHeader = false,
}: {
  /** Draw it as an icon action in the shared header. */
  inHeader?: boolean;
}): React.JSX.Element {
  if (inHeader) return <HeaderAction icon={Printer} label={LABEL} onClick={print} />;
  return (
    <Button onClick={print}>
      <Printer aria-hidden="true" />
      {LABEL}
    </Button>
  );
}
