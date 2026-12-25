import {
  financeV2Api,
  unwrapV2Read,
  type JsonRecord,
  type JsonValue,
} from "./finance-v2";
import { requestJson, type CallOptions } from "./http";
export type GstRecordKind =
  | "SALE"
  | "PURCHASE"
  | "SALE_CREDIT"
  | "PURCHASE_CREDIT";
export type GstOutwardTreatment =
  | "UNCLASSIFIED"
  | "DOMESTIC_TAXABLE"
  | "EXPORT_WITH_TAX"
  | "EXPORT_WITHOUT_TAX"
  | "SEZ_WITH_TAX"
  | "SEZ_WITHOUT_TAX"
  | "DEEMED_EXPORT"
  | "NIL_RATED"
  | "EXEMPT"
  | "NON_GST";
export const GST_ITC_CONDITIONS = {
  business_use: "Used for this business",
  goods_or_services_received: "Goods or services received",
  valid_tax_document: "Valid tax document held",
  supplier_tax_paid: "Supplier tax payment condition checked",
  return_furnished: "Required return furnished",
  within_time_limit: "Within the credit time limit",
  not_blocked: "Credit is not blocked",
  payment_rule_satisfied: "Supplier payment rules checked",
} as const;
export interface Gstr2bRecord extends GstTotals {
  source_ref: string;
  supplier_gstin: string;
  invoice_number: string;
  document_date: string;
  kind: "PURCHASE" | "PURCHASE_CREDIT";
  itc_available: boolean;
  reverse_charge: boolean;
}
export interface Gstr2bStatement {
  source_ref: string;
  period: string;
  gstin: string;
  complete: boolean;
  unsupported_tables?: string[];
  records: Gstr2bRecord[];
}
export interface GstSection {
  code: string;
  label: string;
  count: number;
  totals: GstTotals;
}
export interface GstSections {
  gstr1: GstSection[];
  gstr3b: GstSection[];
  outward_rows: Array<{
    section: string;
    source_ref: string;
    invoice_number: string;
    document_date: string;
    counterparty_gstin: string;
    place_of_supply: string;
    kind: string;
    totals: GstTotals;
  }>;
  unresolved: Array<{
    source_ref: string;
    invoice_number: string;
    reason: string;
  }>;
}
export interface GstRecord {
  counterparty_gstin?: string;
  place_of_supply?: string;
  invoice_value?: string;
  tax_rate?: string;
  outward_treatment?: GstOutwardTreatment;
  purchase_category?: "REGULAR" | "IMPORT_SERVICES" | "IMPORT_GOODS" | "ISD";
  itc_eligibility?: "UNREVIEWED" | "ELIGIBLE" | "INELIGIBLE";
  itc_conditions?: Partial<Record<keyof typeof GST_ITC_CONDITIONS, boolean>>;
  inr_valuation?:
    | (GstTotals & {
        exchange_rate: string;
        valuation_date: string;
        source_ref: string;
        confirmed: boolean;
      })
    | null;
  rcm_tax_paid?: boolean;
  rcm_payment_ref?: string;
  source_ref: string;
  origin_ref: string;
  invoice_number: string;
  document_date: string;
  counterparty: string;
  kind: GstRecordKind;
  currency: string;
  reverse_charge: boolean;
  taxable_amount: string;
  cgst: string;
  sgst: string;
  igst: string;
  cess: string;
  reviewed: boolean;
  excluded: boolean;
  notes: string;
}
export interface GstAdvance {
  source_ref: string;
  receipt_voucher_number: string;
  payment_date: string;
  counterparty: string;
  counterparty_gstin: string;
  registration_status: "UNKNOWN" | "PENDING" | "UNREGISTERED" | "REGISTERED";
  supply_kind: "UNKNOWN" | "GOODS" | "SERVICES";
  currency: string;
  place_of_supply: string;
  gross_amount: string;
  taxable_amount: string;
  cgst: string;
  sgst: string;
  igst: string;
  cess: string;
  tax_rate: string;
  domestic_taxable_confirmed: boolean;
  disposition: "UNREVIEWED" | "OUTSTANDING" | "SAME_PERIOD_INVOICE";
  linked_invoice_source_ref: string;
  reviewed: boolean;
  excluded: boolean;
  notes: string;
}
export function blankGstAdvance(): GstAdvance {
  return {
    source_ref: "",
    receipt_voucher_number: "",
    payment_date: "",
    counterparty: "",
    counterparty_gstin: "",
    registration_status: "UNKNOWN",
    supply_kind: "UNKNOWN",
    currency: "INR",
    place_of_supply: "",
    gross_amount: "",
    taxable_amount: "",
    cgst: "",
    sgst: "",
    igst: "",
    cess: "",
    tax_rate: "",
    domestic_taxable_confirmed: false,
    disposition: "UNREVIEWED",
    linked_invoice_source_ref: "",
    reviewed: false,
    excluded: false,
    notes: "",
  };
}
export interface GstDraftInput {
  period: string;
  /** One of several GSTINs; without it these are the papers of the period. */
  registration_id?: string | null;
  expected_version: number;
  business_name: string;
  gstin: string;
  registration_confirmed: boolean;
  sales_complete: boolean;
  purchases_complete: boolean;
  records: GstRecord[];
  advances?: GstAdvance[];
  gstr2b?: Gstr2bStatement | null;
}
export interface GstTotals {
  taxable_amount: string;
  cgst: string;
  sgst: string;
  igst: string;
  cess: string;
}
export interface GstDraft {
  entity_id: string;
  version: number;
  input: GstDraftInput;
  source_snapshot?: JsonValue;
  snapshot_digest: string;
  created_at: string;
  summary: {
    status: "DRAFT";
    ready_to_file: false;
    filing_available: false;
    as_of: string;
    included: number;
    needs_review: number;
    outside_period: number;
    issues: string[];
    sales: GstTotals;
    purchases: GstTotals;
    advance_review?: {
      rows: Array<{
        source_ref: string;
        receipt_voucher_number: string;
        payment_date: string;
        counterparty: string;
        status: string;
        reason: string;
        documentation_issues?: string[];
        totals?: GstTotals;
      }>;
      included: number;
      needs_review: number;
      goods_invoice_basis: number;
      linked_invoices: number;
    };
    offline_export?: {
      format: string;
      tool_version: string;
      source_url: string;
      archive_sha256: string;
      files: Array<{
        filename: string;
        section: string;
        csv: string;
        records: number;
      }>;
      blocked: Array<{
        source_ref: string;
        invoice_number?: string;
        reason: string;
      }>;
      complete: false;
      instructions: string;
    };
    sections?: GstSections;
    reconciliation?: {
      statement_loaded: boolean;
      statement_complete: boolean;
      rows: Array<{
        source_ref: string;
        invoice_number: string;
        status: string;
        statement_source_ref?: string;
        reason: string;
      }>;
      unmatched_statement: Gstr2bRecord[];
      matched: number;
      missing: number;
      mismatched: number;
      unreviewed: number;
    };
    credit_candidate?: GstTotals;
    liability_before_credit?: GstTotals;
    credit_eligible: GstTotals | null;
    net_tax_payable: null;
  };
}
export function blankGstDraft(period: string): GstDraftInput {
  return {
    period,
    expected_version: 0,
    business_name: "",
    gstin: "",
    registration_confirmed: false,
    sales_complete: false,
    purchases_complete: false,
    records: [],
  };
}
export function blankGstRecord(): GstRecord {
  return {
    source_ref: "",
    origin_ref: "",
    invoice_number: "",
    document_date: "",
    counterparty: "",
    kind: "PURCHASE",
    currency: "INR",
    reverse_charge: false,
    taxable_amount: "",
    cgst: "",
    sgst: "",
    igst: "",
    cess: "",
    reviewed: false,
    excluded: false,
    notes: "",
  };
}
async function readDraft(
  query: Record<string, string>,
  options: CallOptions,
): Promise<GstDraft | null> {
  const data = unwrapV2Read<{ draft: GstDraft | null }>(
    await requestJson<JsonValue>(
      `/api/v2/finance/reads/tax/gst-draft?${new URLSearchParams(query)}`,
      {},
      options,
    ),
  );
  return data.draft;
}
export const gstApi = {
  draft: (period: string, options: CallOptions = {}) =>
    readDraft({ period }, options),
  /** The papers of one registration of a workspace that has several. */
  draftOf: (
    registration_id: string,
    period: string,
    options: CallOptions = {},
  ) => readDraft({ period, registration_id }, options),
  save: (input: GstDraftInput, key: string, options: CallOptions = {}) =>
    financeV2Api.commandWithRecovery(
      "tax.gst.draft.save",
      input as unknown as JsonRecord,
      key,
      options,
    ),
};

/** Strict interchange for working papers. Imported data always needs review. */
export function parseGstRecords(text: string): GstRecord[] {
  const value: unknown = JSON.parse(text);
  const rows = Array.isArray(value)
    ? value
    : (value as { records?: unknown } | null)?.records;
  if (!Array.isArray(rows) || rows.length > 100)
    throw new Error("Choose a JSON register containing up to 100 records.");
  const kinds = ["SALE", "PURCHASE", "SALE_CREDIT", "PURCHASE_CREDIT"];
  const fields = [
    "source_ref",
    "invoice_number",
    "document_date",
    "counterparty",
    "taxable_amount",
    "cgst",
    "sgst",
    "igst",
    "cess",
  ] as const;
  return rows.map((row: unknown, index) => {
    if (!row || typeof row !== "object")
      throw new Error(`Row ${index + 1} is not a document.`);
    const r = row as Record<string, unknown>;
    for (const field of fields)
      if (typeof r[field] !== "string" || !(r[field] as string).trim())
        throw new Error(`Row ${index + 1}: add ${field.replaceAll("_", " ")}.`);
    if (!kinds.includes(String(r.kind)))
      throw new Error(
        `Row ${index + 1}: choose a sale, purchase or credit note.`,
      );
    for (const field of ["taxable_amount", "cgst", "sgst", "igst", "cess"])
      if (!/^\d{1,24}(?:\.\d{1,4})?$/.test(r[field] as string))
        throw new Error(
          `Row ${index + 1}: amounts must be exact decimal strings.`,
        );
    const date = r.document_date as string;
    if (
      !/^\d{4}-\d{2}-\d{2}$/.test(date) ||
      !Number.isFinite(Date.parse(`${date}T00:00:00Z`)) ||
      new Date(`${date}T00:00:00Z`).toISOString().slice(0, 10) !== date
    )
      throw new Error(`Row ${index + 1}: check the document date.`);
    const extra: Partial<GstRecord> = {};
    for (const field of [
      "counterparty_gstin",
      "place_of_supply",
      "invoice_value",
      "tax_rate",
    ] as const)
      if (typeof r[field] === "string") extra[field] = r[field] as string;
    for (const [field, allowed] of Object.entries({
      outward_treatment: [
        "UNCLASSIFIED",
        "DOMESTIC_TAXABLE",
        "EXPORT_WITH_TAX",
        "EXPORT_WITHOUT_TAX",
        "SEZ_WITH_TAX",
        "SEZ_WITHOUT_TAX",
        "DEEMED_EXPORT",
        "NIL_RATED",
        "EXEMPT",
        "NON_GST",
      ],
      purchase_category: ["REGULAR", "IMPORT_SERVICES", "IMPORT_GOODS", "ISD"],
      itc_eligibility: ["UNREVIEWED", "ELIGIBLE", "INELIGIBLE"],
    })) {
      if (r[field] !== undefined && !allowed.includes(String(r[field])))
        throw new Error(
          `Row ${index + 1}: check ${field.replaceAll("_", " ")}.`,
        );
      if (r[field] !== undefined) Object.assign(extra, { [field]: r[field] });
    }
    if (r.itc_conditions && typeof r.itc_conditions === "object")
      extra.itc_conditions = Object.fromEntries(
        Object.keys(GST_ITC_CONDITIONS).map((k) => [
          k,
          (r.itc_conditions as Record<string, unknown>)[k] === true,
        ]),
      );
    extra.rcm_tax_paid = r.rcm_tax_paid === true;
    extra.rcm_payment_ref =
      typeof r.rcm_payment_ref === "string" ? r.rcm_payment_ref : "";
    if (r.inr_valuation != null) {
      const v = r.inr_valuation as Record<string, unknown>;
      for (const k of [
        "taxable_amount",
        "cgst",
        "sgst",
        "igst",
        "cess",
        "exchange_rate",
      ])
        if (
          typeof v[k] !== "string" ||
          !/^\d{1,24}(?:\.\d{1,4})?$/.test(v[k] as string)
        )
          throw new Error(
            `Row ${index + 1}: check exact INR valuation amounts.`,
          );
      if (
        typeof v.valuation_date !== "string" ||
        typeof v.source_ref !== "string"
      )
        throw new Error(`Row ${index + 1}: add the valuation date and source.`);
      extra.inr_valuation = v as unknown as GstRecord["inr_valuation"];
    }
    return {
      ...extra,
      ...Object.fromEntries(fields.map((field) => [field, r[field]])),
      origin_ref: typeof r.origin_ref === "string" ? r.origin_ref : "",
      kind: r.kind,
      currency: typeof r.currency === "string" ? r.currency : "INR",
      reverse_charge: r.reverse_charge === true,
      reviewed: false,
      excluded: false,
      notes: typeof r.notes === "string" ? r.notes : "",
    } as GstRecord;
  });
}
export function gstReviewPackage(draft: GstDraft): string {
  return JSON.stringify(
    {
      format: "ledgermind-gst-working-papers-v1",
      notice:
        "DRAFT working papers with section schedules and evidence checks. Not a filed return. Review eligibility, unresolved items and statutory portal validation before submission.",
      ...draft,
    },
    null,
    2,
  );
}
