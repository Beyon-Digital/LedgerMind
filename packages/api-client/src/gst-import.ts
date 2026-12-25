import {
  blankGstRecord,
  type GstDraft,
  type GstRecord,
  type Gstr2bStatement,
  type Gstr2bRecord,
} from "./gst";

/** Preserve JSON numeric lexemes before parsing. Monetary values never pass through Number. */
export function exactJson(text: string): unknown {
  if (text.length > 1_000_000)
    throw new Error("Choose a file smaller than 1 MB.");
  let output = "",
    quoted = false,
    escaped = false;
  for (let i = 0; i < text.length; ) {
    const c = text[i]!;
    if (quoted) {
      output += c;
      i++;
      if (escaped) escaped = false;
      else if (c === "\\") escaped = true;
      else if (c === '"') quoted = false;
      continue;
    }
    if (c === '"') {
      quoted = true;
      output += c;
      i++;
      continue;
    }
    if (c === "-" || /[0-9]/.test(c)) {
      const token = /^-?(?:0|[1-9]\d*)(?:\.\d+)?(?:[eE][+-]?\d+)?/.exec(
        text.slice(i),
      )?.[0];
      if (!token) throw new Error("Invalid JSON number.");
      output += JSON.stringify(token);
      i += token.length;
    } else {
      output += c;
      i++;
    }
  }
  return JSON.parse(output);
}
type Obj = Record<string, unknown>;
const object = (v: unknown): Obj =>
  v && typeof v === "object" && !Array.isArray(v) ? (v as Obj) : {};
const str = (v: unknown): string => (typeof v === "string" ? v : "");
const amount = (v: unknown, required = false): string => {
  if (required && v === undefined)
    throw new Error(
      "Every GSTR-2B invoice needs its taxable value from the source.",
    );
  const s = v === undefined ? "0.0000" : str(v);
  if (!/^\d{1,24}(?:\.\d{1,4})?$/.test(s))
    throw new Error(
      "GSTR-2B amounts must be non-negative decimals with up to 4 decimal places.",
    );
  return s;
};
const date = (v: unknown): string => {
  const s = str(v);
  const d = /^(\d{2})-(\d{2})-(\d{4})$/.exec(s);
  return d ? `${d[3]}-${d[2]}-${d[1]}` : s;
};
export function parseGstr2b(
  text: string,
  source_ref: string,
): { statement: Gstr2bStatement; warnings: string[] } {
  const root = object(exactJson(text));
  const warnings: string[] = [];
  const unsupported_tables: string[] = [];
  let period = str(root.period),
    gstin = str(root.gstin);
  let rows: Gstr2bRecord[] = [];
  if (Array.isArray(root.records)) {
    rows = root.records.map((v) => {
      const r = object(v);
      if (!["PURCHASE", "PURCHASE_CREDIT"].includes(str(r.kind)))
        throw new Error(
          "Choose purchase invoices or purchase credit notes in GSTR-2B.",
        );
      return {
        source_ref: str(r.source_ref) || source_ref,
        supplier_gstin: str(r.supplier_gstin),
        invoice_number: str(r.invoice_number),
        document_date: date(r.document_date),
        kind: r.kind as Gstr2bRecord["kind"],
        taxable_amount: amount(r.taxable_amount, true),
        cgst: amount(r.cgst),
        sgst: amount(r.sgst),
        igst: amount(r.igst),
        cess: amount(r.cess),
        itc_available: r.itc_available === true,
        reverse_charge: r.reverse_charge === true,
      };
    });
  } else {
    // Recognized invoice-table subset only. Completeness always requires explicit review.
    const data = object(root.data ?? root);
    const docs = object(data.docdata);
    gstin = str(data.gstin);
    const ret = str(data.rtnprd);
    period = /^\d{6}$/.test(ret) ? `${ret.slice(2)}-${ret.slice(0, 2)}` : "";
    if (!Array.isArray(docs.b2b))
      throw new Error(
        "This GSTR-2B format is not recognized. Import a normalized invoice register with period, GSTIN and records.",
      );
    for (const supplier of docs.b2b) {
      const s = object(supplier);
      if (!Array.isArray(s.inv)) continue;
      for (const invoice of s.inv) {
        const r = object(invoice);
        rows.push({
          source_ref,
          supplier_gstin: str(s.ctin),
          invoice_number: str(r.inum),
          document_date: date(r.dt),
          kind: "PURCHASE",
          taxable_amount: amount(r.txval, true),
          cgst: amount(r.cgst),
          sgst: amount(r.sgst),
          igst: amount(r.igst),
          cess: amount(r.cess),
          itc_available: r.itcavl === "Y",
          reverse_charge: r.rev === "Y",
        });
      }
    }
    warnings.push(
      "Recognized B2B invoice table only. Check credit notes, amendments, imports and other tables against the original before confirming completeness.",
    );
    for (const key of Object.keys(docs))
      if (
        key !== "b2b" &&
        docs[key] != null &&
        (!Array.isArray(docs[key]) || (docs[key] as unknown[]).length > 0)
      ) {
        unsupported_tables.push(key);
        warnings.push(
          `Table ${key} needs separate review; it was not imported. Import a complete normalized register before confirming completeness.`,
        );
      }
  }
  if (!/^\d{4}-(0[1-9]|1[0-2])$/.test(period) || !gstin)
    throw new Error("The GSTR-2B period and recipient GSTIN are required.");
  if (rows.length > 10_000)
    throw new Error(
      "This draft supports up to 10,000 GSTR-2B invoice records.",
    );
  return {
    statement: {
      source_ref,
      period,
      gstin,
      complete: false,
      unsupported_tables,
      records: rows,
    },
    warnings,
  };
}
export function suggestGstFields(text: string): Partial<GstRecord> {
  if (text.length > 1_000_000)
    throw new Error("Document text exceeds the review limit.");
  const patch: Partial<GstRecord> = { reviewed: false };
  const invoice =
    /(?:invoice\s*(?:number|no\.?|#)|tax\s*invoice\s*(?:number|no\.?|#))\s*[:#]?\s*([A-Z0-9][A-Z0-9/_.-]{2,60})/i.exec(
      text,
    );
  if (invoice) patch.invoice_number = invoice[1];
  const dated =
    /(?:invoice\s*date|date\s*of\s*invoice)\s*:?\s*(\d{4}-\d{2}-\d{2}|\d{2}[-/]\d{2}[-/]\d{4})/i.exec(
      text,
    )?.[1];
  if (dated)
    patch.document_date = dated.includes("/")
      ? date(dated.replaceAll("/", "-"))
      : date(dated);
  const currencies = [
    ...new Set(text.match(/\b(?:INR|USD|EUR|GBP|AED|SGD)\b/g) ?? []),
  ];
  if (currencies.length === 1) patch.currency = currencies[0];
  for (const field of [
    "taxable_amount",
    "cgst",
    "sgst",
    "igst",
    "cess",
  ] as const) {
    const label =
      field === "taxable_amount"
        ? "(?:taxable\\s*(?:value|amount)|taxable\\s*subtotal)"
        : `\\b${field}\\b`;
    const re = new RegExp(
      `${label}[^\\n\\d+\\-(]{0,16}(?:INR|USD|₹|\\$)?\\s*([\\d,]+\\.\\d{2,4})(?![\\d%])`,
      "ig",
    );
    const matches = [...text.matchAll(re)]
      .map((m) => m[1]!)
      .filter((value) => {
        const whole = value.split(".")[0]!;
        return (
          !whole.includes(",") ||
          /^\d{1,3}(?:,\d{3})+$/.test(whole) ||
          /^\d{1,2}(?:,\d{2})*,\d{3}$/.test(whole)
        );
      })
      .map((value) => value.replaceAll(",", ""));
    if (matches.length === 1 && /^\d{1,24}\.\d{2,4}$/.test(matches[0]!))
      patch[field] = matches[0];
  }
  if (/\breverse\s+charge\b/i.test(text))
    patch.notes =
      "Source mentions reverse charge. Confirm whether it applies before choosing treatment.";
  return patch;
}
const cell = (v: string): string =>
  '"' + (/^[=+@\-\t\r]/.test(v) ? "'" + v : v).replaceAll('"', '""') + '"';
export function gstSectionsCsv(draft: GstDraft): string {
  const rows = [
    [
      "Return",
      "Section",
      "Description",
      "Documents",
      "Taxable value",
      "CGST",
      "SGST",
      "IGST",
      "Cess",
      "Revision",
      "Digest",
    ],
  ];
  for (const kind of ["gstr1", "gstr3b"] as const)
    for (const s of draft.summary.sections?.[kind] ?? [])
      rows.push([
        kind.toUpperCase(),
        s.code,
        s.label,
        String(s.count),
        s.totals.taxable_amount,
        s.totals.cgst,
        s.totals.sgst,
        s.totals.igst,
        s.totals.cess,
        String(draft.version),
        draft.snapshot_digest,
      ]);
  return "\ufeff" + rows.map((r) => r.map(cell).join(",")).join("\r\n");
}
export function gstInvoiceTemplate(): string {
  return JSON.stringify(
    {
      records: [
        {
          ...blankGstRecord(),
          source_ref: "your-original-reference",
          invoice_number: "",
          document_date: "",
          counterparty: "",
        },
      ],
    },
    null,
    2,
  );
}

/** Standard monthly generation date; portal availability and IMS recomputation still need checking. */
export function gstr2bExpectedDate(period: string): string {
  if (!/^\d{4}-(0[1-9]|1[0-2])$/.test(period))
    throw new Error("Choose a valid return month.");
  const [year, month] = period.split("-").map(Number);
  return `${month === 12 ? year! + 1 : year}-${String(month === 12 ? 1 : month! + 1).padStart(2, "0")}-14`;
}
