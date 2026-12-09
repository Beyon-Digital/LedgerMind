//! What each kind of document is called and where it lives. Quotes and credit
//! notes share the invoice screens; only the words and addresses differ.

export interface DocumentWords {
  /** Lower case, as in "Review quote". */
  noun: string;
  title: string;
  /** The list it belongs to. */
  list: string;
  /** Where its own screens hang: `<base>/<id>`. */
  base: string;
  party: "CUSTOMER" | "VENDOR";
}

const INVOICE: DocumentWords = {
  noun: "invoice",
  title: "Invoice",
  list: "/app/money/incoming",
  base: "/app/money/invoices",
  party: "CUSTOMER",
};

const WORDS: Record<string, DocumentWords> = {
  INVOICE,
  QUOTE: {
    noun: "quote",
    title: "Quote",
    list: "/app/sales/quotes",
    base: "/app/sales/quotes",
    party: "CUSTOMER",
  },
  CREDIT_NOTE: {
    noun: "credit note",
    title: "Credit note",
    list: "/app/sales/credit-notes",
    base: "/app/sales/credit-notes",
    party: "CUSTOMER",
  },
  DEBIT_NOTE: {
    noun: "vendor credit",
    title: "Vendor credit",
    list: "/app/purchases/vendor-credits",
    base: "/app/purchases/vendor-credits",
    party: "VENDOR",
  },
};

export function documentWords(kind: string | null | undefined): DocumentWords {
  return WORDS[kind ?? ""] ?? INVOICE;
}

export function documentPath(
  kind: string | null | undefined,
  headerId: string,
  screen?: "review" | "issued" | "edit",
): string {
  return `${documentWords(kind).base}/${headerId}${screen ? `/${screen}` : ""}`;
}
