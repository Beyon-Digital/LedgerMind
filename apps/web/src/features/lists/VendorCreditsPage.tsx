//! Purchases → Vendor credits: what vendors have credited back.

import { documentPath } from "../money-in/kinds";
import { DocumentList } from "./DocumentList";

export function VendorCreditsPage(): React.JSX.Element {
  return (
    <DocumentList
      kind="DEBIT_NOTE"
      title="Vendor credits"
      noun="vendor credits"
      icon="document"
      emptyMessage="No vendor credits yet."
      row={(entry, base) => ({ ...base, href: documentPath("DEBIT_NOTE", entry.header_id) })}
    />
  );
}
