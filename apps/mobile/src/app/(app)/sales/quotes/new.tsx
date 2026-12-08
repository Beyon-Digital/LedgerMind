import { InvoiceNewScreen } from "../../../../screens/money/InvoiceNewScreen";

/** A quote is made with the invoice form; `?headerId=` edits a draft. */
export default function Route() {
  return <InvoiceNewScreen kind="QUOTE" />;
}
