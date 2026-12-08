//! The picture for a bill's state and for a document's kind. Decorative: the
//! row's badge and words carry the meaning.

import type { IconName } from "@finops/icons";

const BILL_ICONS: Record<string, IconName> = {
  RECEIVED: "inbox",
  SUBMITTED: "clock",
  APPROVED: "check",
  POSTED: "book",
  REJECTED: "error",
  CANCELLED: "close",
  DUPLICATE: "copy",
};

export function billIcon(lifecycle: string, duplicateState?: string): IconName {
  if (duplicateState === "SUSPECT") return "warning";
  return BILL_ICONS[lifecycle] ?? "receipt";
}

const DOCUMENT_ICONS: Record<string, IconName> = {
  SUPPLIER_BILL: "money-out",
  RECEIPT: "receipt",
  BANK_STATEMENT: "bank",
};

export function documentTypeIcon(documentType: string): IconName {
  return DOCUMENT_ICONS[documentType] ?? "document";
}
