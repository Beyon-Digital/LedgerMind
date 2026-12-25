//! India tax in depth: HSN/SAC codes, input credit, composition, GST facts,
//! tax withheld (TDS) and collected (TCS), and the e-invoice and e-way bill
//! files. Every amount is exact decimal text: show it, never add it up.
//!
//! The withholding rates and the composition rates are approximate until
//! somebody has checked them; `approximate` says so on every read that uses
//! them. The two portal files are only downloads: nothing is sent.

import { ApiError } from "./errors";
import { financeV2Api, unwrapV2Read } from "./finance-v2";
import type { JsonRecord } from "./finance-v2";
import type { MoneyString, UuidString } from "./finance-v2.generated";
import { requestJson } from "./http";
import type { CallOptions } from "./http";

const READS = "/api/v2/finance/reads/tax";

// ---------------------------------------------------------------------------
// HSN and SAC codes
// ---------------------------------------------------------------------------

export type IndiaItemKind = "GOOD" | "SERVICE";

export interface HsnMatch {
  code: string;
  description: string;
}

export interface HsnSearch {
  matches: HsnMatch[];
  dictionary_version: string;
  /** False while the list of four-digit headings has gaps: a code that is not
   * found can still be right. */
  headings_complete: boolean;
}

export interface UnclassifiedItem {
  catalog_item_id: UuidString;
  sku: string;
  label: string;
  item_kind: string;
  hsn_sac: string | null;
  tax_category: string | null;
  /** Send back as `expected_version` when classifying. */
  row_version: number;
  problem: string;
}

export interface UnclassifiedItems {
  items: UnclassifiedItem[];
  truncated: boolean;
  dictionary_version: string;
}

export interface ItemClassification {
  classification_id: UuidString;
  seq: number;
  writer: string;
  prev_hsn_sac: string | null;
  prev_tax_category: string | null;
  hsn_sac: string | null;
  description: string | null;
  tax_category: string | null;
  origin: string;
  confidence: string | null;
  rationale: string | null;
  approved_by_kind: string | null;
  approved_by_id: string | null;
  approval_id: UuidString | null;
  policy_decision_id: UuidString | null;
  dictionary_version: string | null;
  created_at: string | null;
}

export interface ClassifyItemInput {
  catalog_item_id: UuidString;
  expected_version: number;
  hsn_sac: string;
  tax_category: string;
}

export interface ItemClassified {
  catalog_item_id: UuidString;
  hsn_sac: string | null;
  tax_category: string | null;
  row_version: number;
}

// ---------------------------------------------------------------------------
// what a person says about the tax of a draft
// ---------------------------------------------------------------------------

/** `tax_inputs` of `commercial.document.draft` and `.update`. In an update a
 * key left out keeps what was stored, and `null` clears it. Only a person may
 * send any of these. */
export interface DocumentTaxInputs {
  /** Replaces the rule's answer; the reason has at least ten characters. */
  reverse_charge?: { value: boolean; reason: string } | null;
  /** Bills only. */
  withholding?:
    | { section: string; catch_up_base?: MoneyString }
    | { none_reason: string }
    | null;
  /** Invoices only. */
  collection?: { section: string } | null;
}

export type ItcOutcome = "ELIGIBLE" | "INELIGIBLE" | "UNREVIEWED";

/** `itc_override` of one purchase line. */
export interface ItcOverride {
  outcome: Exclude<ItcOutcome, "UNREVIEWED">;
  reason: string;
}

/** The `input_credit` `commercial/preview_totals` adds to a purchase line. */
export interface LineInputCredit {
  eligibility: ItcOutcome;
  /** A rule names this supply as blocked credit. */
  blocked: boolean;
  rule_key: string | null;
  reason: string | null;
  /** The facts a rule asked for that nobody has stated. */
  unevaluated: string[];
  overridden: boolean;
  override_reason: string | null;
}

/** A bill of the same year that says nothing about withholding. */
export interface NotAssessedBill {
  header_id: UuidString;
  document_number: string | null;
  accounting_date: string | null;
  net_total: MoneyString;
  currency: string;
}

export type WithholdingRateSource = "CERTIFICATE" | "NO_PAN" | "DEDUCTEE_KIND";

export type DeducteeKind = "INDIVIDUAL_HUF" | "OTHER";

/** What issuing a bill draft would withhold. */
export interface WithholdingAmounts {
  section: string;
  rate: string;
  rate_source: WithholdingRateSource;
  certificate_number: string | null;
  deductee_kind: DeducteeKind | null;
  has_pan: boolean;
  base: MoneyString;
  catch_up_base: MoneyString;
  /** Tax already withheld on advances, used by this bill. */
  advance_offset: MoneyString;
  /** What the bill itself withholds. */
  amount: MoneyString;
  net_payable: MoneyString;
  below_threshold: boolean;
  /** Earlier base of the year that nothing was withheld on. */
  catch_up_suggestion: MoneyString | null;
  not_withheld_documents: {
    header_id: UuidString;
    document_number: string | null;
    accounting_date: string;
    base: MoneyString;
  }[];
  not_assessed: NotAssessedBill[];
  approximate: boolean;
}

/** What issuing an invoice draft would collect. */
export interface CollectionAmounts {
  section: string;
  rate: string;
  rate_source: WithholdingRateSource;
  has_pan: boolean;
  base: MoneyString;
  amount: MoneyString;
  /** The invoice and the tax together. */
  total_due: MoneyString;
  below_threshold: boolean;
  approximate: boolean;
}

/** The draft names a section it could not issue under. */
export interface WithholdingProblem {
  section: string;
  problem: string;
}

/** The India fields `commercial/preview_totals` adds to its `tax`. */
export interface IndiaDraftTaxHeader {
  reverse_charge_override: {
    value: boolean;
    reason: string;
    set_by: string;
  } | null;
  /** `false`: the enabled pack decides no input credit. `null`: a sale. */
  input_credit_checked: boolean | null;
  withholding:
    | WithholdingAmounts
    | WithholdingProblem
    | { section: null; none_reason: string }
    | null;
  collection: CollectionAmounts | WithholdingProblem | null;
}

export function hasWithholdingProblem(
  value: IndiaDraftTaxHeader["withholding"] | IndiaDraftTaxHeader["collection"],
): value is WithholdingProblem {
  return value !== null && "problem" in value;
}

/** `withholding` of `payments.payment.record`: an advance, with no bills. The
 * amount paid is the cash; the server works out the tax on top. */
export interface AdvanceWithholdingInput {
  section: string;
}

/** `withholding` of `payments.receipt.record`: what the customer kept back
 * from the invoices the receipt pays. */
export interface ReceiptWithholdingInput {
  section: string;
  withheld_amount: MoneyString;
  certificate_ref?: string;
}

// ---------------------------------------------------------------------------
// seller details, units and the composition scheme
// ---------------------------------------------------------------------------

export interface SellerDetails {
  detail_id: UuidString;
  registration_id: UuidString;
  revision: number;
  legal_name: string;
  trade_name: string | null;
  address1: string;
  address2: string | null;
  place: string;
  pincode: string;
  state_code: string;
  phone: string | null;
  email: string | null;
  einvoice_applicable: boolean;
}

export interface SaveSellerDetailsInput
  extends Omit<SellerDetails, "detail_id" | "revision"> {
  /** The revision the person edited; 0 when there was none. */
  expected_revision: number;
}

export interface GstUnits {
  units: {
    uom_code: string;
    label: string;
    gst_uqc: string | null;
    /** Send back as `expected_version`. */
    row_version: number;
  }[];
  /** The GST unit codes to choose from. */
  codes: { code: string; name: string }[];
}

export type GstScheme = "REGULAR" | "COMPOSITION";
export type CompositionCategory =
  | "MANUFACTURER"
  | "TRADER"
  | "RESTAURANT"
  | "SERVICES";

export interface RegistrationScheme {
  registration_id: UuidString;
  as_of: string;
  scheme: GstScheme;
  composition_category: CompositionCategory | null;
  events: {
    seq: number;
    scheme: GstScheme;
    composition_category: CompositionCategory | null;
    effective_from: string;
    recorded_by_kind: string;
    recorded_by_id: string;
    created_at: string;
  }[];
}

export interface CompositionLiability {
  registration_id: UuidString;
  /** `2026-Q2`: calendar quarters. */
  quarter: string;
  from: string;
  to: string;
  documents: number;
  /** Not in the turnover: their amounts are not in rupees. */
  foreign_currency_documents: number;
  approximate: boolean;
  categories: {
    category: CompositionCategory;
    rate: string;
    turnover: MoneyString;
    tax: MoneyString;
    cgst: MoneyString;
    sgst: MoneyString;
  }[];
  total_tax: MoneyString;
}

export interface DocumentGstFacts {
  header_id: UuidString;
  registration_id: UuidString;
  seller_detail_id: UuidString | null;
  seller_gstin: string;
  supply_type: "B2B" | "B2C" | "SEZWP" | "SEZWOP" | "EXPWP" | "EXPWOP" | "DEXP";
  place_of_supply: string | null;
  reverse_charge: boolean;
  document_title: string;
  counterparty_gstin: string | null;
  counterparty_treatment: string | null;
  line_facts: {
    line_id: UuidString;
    ordinal: number;
    is_service: boolean | null;
    hsn_sac: string | null;
    uqc: string | null;
  }[];
  einvoice_applicable: boolean;
}

export interface DocumentGstFactsRead {
  header_id: UuidString;
  facts: DocumentGstFacts | null;
  absent_reason: "not_issued" | "issued_without_gst_facts" | null;
}

// ---------------------------------------------------------------------------
// tax withheld and collected
// ---------------------------------------------------------------------------

export interface WithholdingSection {
  section: string;
  name: string;
  direction: "DEDUCT" | "COLLECT";
  events: ("BILL" | "VENDOR_PAYMENT" | "INVOICE" | "CUSTOMER_RECEIPT")[];
  rates: { deductee_kind: DeducteeKind | "ANY"; rate: string }[];
  no_pan_rate: string;
  threshold_single?: MoneyString;
  threshold_aggregate?: MoneyString;
  base: "TAXABLE_VALUE" | "DOCUMENT_TOTAL";
  effective_from?: string;
  effective_to?: string;
  source_ref: string;
}

/** `sections` is empty when no withholding registration is enabled. */
export type WithholdingSections =
  | { enabled: false; sections: [] }
  | {
      enabled: true;
      registration_id: UuidString;
      pack_version: string;
      approximate: boolean;
      date: string;
      sections: WithholdingSection[];
    };

/** A lower-deduction certificate a party gave. */
export interface WithholdingCertificate {
  number: string;
  section: string;
  rate: string;
  valid_from: string;
  valid_to: string;
  /** The most base it covers. */
  amount_limit: MoneyString;
}

export interface PartyWithholding {
  party_id: UuidString;
  revision: number;
  has_pan: boolean;
  deductee_kind: DeducteeKind | null;
  deductee_kind_source: "profile" | "pan" | null;
  deductee_kind_override: DeducteeKind | null;
  default_section: string | null;
  certificates: WithholdingCertificate[];
}

export interface SavePartyWithholdingInput {
  party_id: UuidString;
  /** The revision the person edited; 0 when there was none. */
  expected_revision: number;
  deductee_kind_override: DeducteeKind | null;
  default_section: string | null;
  certificates: WithholdingCertificate[];
}

export interface WithholdingYear {
  party_id: UuidString;
  section: string;
  financial_year: string;
  from: string;
  to: string;
  documents: number;
  base: MoneyString;
  /** The part of `base` from advances no bill has used yet. */
  advance_base: MoneyString;
  not_withheld_base: MoneyString;
  withheld: MoneyString;
  not_assessed: NotAssessedBill[];
}

/** What an issued document withheld or collected, frozen when it issued. */
export interface DocumentWithholding {
  withholding_id: UuidString;
  section: string;
  direction: "DEDUCT" | "COLLECT";
  financial_year: string;
  deductee_kind: DeducteeKind | null;
  pan_status: "VALID" | "MISSING";
  certificate_number: string | null;
  rate: string;
  rate_source: WithholdingRateSource;
  base: MoneyString;
  catch_up_base: MoneyString;
  advance_offset: MoneyString;
  amount: MoneyString;
  below_threshold: boolean;
  account_number: string;
  journal_id: UuidString | null;
  pack_version: string;
}

// ---------------------------------------------------------------------------
// files for the portals
// ---------------------------------------------------------------------------

/** Something that stops an export, in words a person can act on. */
export interface ExportIssue {
  code: string;
  line?: number;
  message: string;
}

/** One document's e-invoice file. `payload` is the file's exact text: save it
 * as it is, since reading it as JSON would round its numbers. */
export type EInvoiceExport =
  | {
      header_id: UuidString;
      schema_version: string;
      payload: string;
      digest: string;
      issues: [];
    }
  | {
      header_id: UuidString;
      number: string;
      schema_version: string;
      payload: null;
      issues: ExportIssue[];
    };

/** Several e-invoices: one file of all that can be exported, and what each
 * document gives or lacks. */
export type EInvoiceBatch = {
  schema_version: string;
  documents: EInvoiceExport[];
} & ({ payload: string; digest: string } | { payload: null });

export interface EWayBillTransport {
  mode: "ROAD" | "RAIL" | "AIR" | "SHIP";
  distance_km: number;
  transporter_id?: string;
  transporter_name?: string;
  /** The transporter's document number and date (`YYYY-MM-DD`). */
  doc_no?: string;
  doc_date?: string;
  vehicle_no?: string;
  vehicle_type?: "REGULAR" | "OVER_DIMENSIONAL";
}

export interface EWayBillConsignment {
  number: string;
  /** The goods with their tax. */
  value: MoneyString;
  /** `null` while no pack states a threshold. */
  below_threshold: boolean | null;
}

/** One e-way bill file. One refused document refuses the file; an entry with
 * an empty `number` is about the transport details. */
export type EWayBillExport = {
  schema_version: string;
  consignments: EWayBillConsignment[];
} & (
  | { payload: string; digest: string; refused: [] }
  | { payload: null; refused: { number: string; issues: ExportIssue[] }[] }
);

/** The most documents one export takes. */
export const EXPORT_MAX_DOCUMENTS = 100;

/** Every problem of an export as sentences, the document's number first when
 * more than one document was chosen. */
export function exportProblems(
  refused: readonly { number: string; issues: readonly ExportIssue[] }[],
): string[] {
  return refused.flatMap(({ number, issues }) =>
    issues.map((issue) =>
      number && refused.length > 1
        ? `${number}: ${issue.message}`
        : issue.message,
    ),
  );
}

/** A file name from a document number: `INV/2026-1` is `INV-2026-1.json`. */
export function exportFileName(prefix: string, number: string): string {
  const safe = number.replace(/[^A-Za-z0-9-]+/g, "-").replace(/^-+|-+$/g, "");
  return `${prefix}${safe ? `-${safe}` : ""}.json`;
}

// ---------------------------------------------------------------------------
// calls
// ---------------------------------------------------------------------------

type Query = Record<string, string | number | undefined>;

async function read<T>(
  name: string,
  query: Query,
  options: CallOptions,
): Promise<T> {
  const params = new URLSearchParams();
  for (const [key, value] of Object.entries(query))
    if (value !== undefined) params.set(key, String(value));
  const text = params.toString();
  return unwrapV2Read<T>(
    await requestJson(`${READS}/${name}${text ? `?${text}` : ""}`, {}, options),
  );
}

async function readWithBody<T>(
  name: string,
  body: object,
  options: CallOptions,
): Promise<T> {
  return unwrapV2Read<T>(
    await requestJson(
      `${READS}/${name}`,
      { method: "POST", body: JSON.stringify(body) },
      options,
    ),
  );
}

async function run<T>(
  operation: string,
  payload: object,
  key: string,
  options: CallOptions,
): Promise<T> {
  const done = await financeV2Api.commandWithRecovery(
    operation,
    payload as JsonRecord,
    key,
    options,
  );
  // A refusal can be recorded and answered with 200, which is not a success.
  const { state, error_code: code, error_reason: reason } = done.receipt;
  if (state !== "SUCCEEDED")
    throw new ApiError(
      409,
      "conflict",
      reason ?? code ?? "",
      code ?? undefined,
    );
  return done.receipt.result as T;
}

export const indiaTaxApi = {
  /** By the start of a code, or by words. */
  searchHsn: (
    params: { q: string; kind?: IndiaItemKind; limit?: number },
    options: CallOptions = {},
  ) => read<HsnSearch>("hsn-search", { ...params }, options),
  unclassifiedItems: (
    params: { limit?: number } = {},
    options: CallOptions = {},
  ) => read<UnclassifiedItems>("unclassified-items", { ...params }, options),
  itemClassifications: async (itemId: UuidString, options: CallOptions = {}) =>
    (
      await read<{ entries: ItemClassification[] }>(
        "item-classifications",
        { catalog_item_id: itemId },
        options,
      )
    ).entries,
  classifyItem: (
    input: ClassifyItemInput,
    key: string,
    options: CallOptions = {},
  ) => run<ItemClassified>("commercial.catalog.classify", input, key, options),

  sellerDetails: (registrationId: UuidString, options: CallOptions = {}) =>
    read<{ details: SellerDetails | null; can_configure: boolean }>(
      "registration-details",
      { registration_id: registrationId },
      options,
    ),
  saveSellerDetails: (
    input: SaveSellerDetailsInput,
    key: string,
    options: CallOptions = {},
  ) =>
    run<{ registration_id: UuidString; revision: number }>(
      "tax.registration.save_details",
      input,
      key,
      options,
    ),
  units: (options: CallOptions = {}) => read<GstUnits>("units", {}, options),
  setUnitCode: (
    input: {
      uom_code: string;
      expected_version: number;
      gst_uqc: string | null;
    },
    key: string,
    options: CallOptions = {},
  ) =>
    run<{ uom_code: string; gst_uqc: string | null; row_version: number }>(
      "commercial.uom.set_gst_uqc",
      input,
      key,
      options,
    ),
  documentFacts: (headerId: UuidString, options: CallOptions = {}) =>
    read<DocumentGstFactsRead>(
      "document-facts",
      { header_id: headerId },
      options,
    ),

  registrationScheme: (
    registrationId: UuidString,
    asOf: string,
    options: CallOptions = {},
  ) =>
    read<RegistrationScheme>(
      "registration-scheme",
      { registration_id: registrationId, as_of: asOf },
      options,
    ),
  setScheme: (
    input: {
      registration_id: UuidString;
      scheme: GstScheme;
      composition_category: CompositionCategory | null;
      effective_from: string;
    },
    key: string,
    options: CallOptions = {},
  ) =>
    run<{ registration_id: UuidString; seq: number }>(
      "tax.registration.set_scheme",
      input,
      key,
      options,
    ),
  compositionLiability: (
    registrationId: UuidString,
    quarter: string,
    options: CallOptions = {},
  ) =>
    read<CompositionLiability>(
      "composition-liability",
      { registration_id: registrationId, quarter },
      options,
    ),

  withholdingSections: (date: string, options: CallOptions = {}) =>
    read<WithholdingSections>("withholding-sections", { date }, options),
  partyWithholding: (partyId: UuidString, options: CallOptions = {}) =>
    read<PartyWithholding>("withholding-party", { party_id: partyId }, options),
  savePartyWithholding: (
    input: SavePartyWithholdingInput,
    key: string,
    options: CallOptions = {},
  ) =>
    run<{ party_id: UuidString; revision: number }>(
      "tax.withholding.party_profile.save",
      input,
      key,
      options,
    ),
  /** `fy` is a financial year such as `2026-27`. */
  withholdingYear: (
    params: { party_id: UuidString; section: string; fy: string },
    options: CallOptions = {},
  ) => read<WithholdingYear>("withholding-ytd", { ...params }, options),
  documentWithholding: async (
    headerId: UuidString,
    options: CallOptions = {},
  ) =>
    (
      await read<{ withholding: DocumentWithholding | null }>(
        "document-withholding",
        { header_id: headerId },
        options,
      )
    ).withholding,

  eInvoice: (headerId: UuidString, options: CallOptions = {}) =>
    read<EInvoiceExport>("einvoice", { header_id: headerId }, options),
  eInvoices: (headerIds: readonly UuidString[], options: CallOptions = {}) =>
    readWithBody<EInvoiceBatch>(
      "einvoice-batch",
      { header_ids: headerIds },
      options,
    ),
  /** The transport details are used for the file and not kept. */
  eWayBill: (
    headerIds: readonly UuidString[],
    transport: EWayBillTransport,
    options: CallOptions = {},
  ) =>
    readWithBody<EWayBillExport>(
      "ewaybill",
      { header_ids: headerIds, transport },
      options,
    ),
};
