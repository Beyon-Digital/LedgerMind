//! India GST returns worked out from the books: the filing calendar, GSTR-1
//! and GSTR-3B, GSTR-2B, the files for the portal, and recording what was filed
//! and paid. Every amount is exact decimal text: show it, never add it up.
//!
//! Every call names the registration it is about, so a workspace with several
//! GSTINs never mixes their figures. Nothing here is sent to the portal: a
//! person uploads the file, files the return and pays, and then records it.

import { financeV2Api, unwrapV2Read } from "./finance-v2";
import type { JsonRecord } from "./finance-v2";
import type { MoneyString, UuidString } from "./finance-v2.generated";
import { GST_ITC_CONDITIONS } from "./gst";
import { requestJson } from "./http";
import type { CallOptions } from "./http";

const READS = "/api/v2/finance/reads/tax";

export type GstReturnForm = "GSTR1" | "GSTR3B";
export type GstFilingFrequency = "MONTHLY" | "QUARTERLY";

/** One tax period: a month, or a quarter that starts in this month. */
export interface GstPeriodRef {
  registration_id: UuidString;
  /** `YYYY-MM`. */
  period_start: string;
  period_months: 1 | 3;
}

export interface GstReturnRef extends GstPeriodRef {
  form: GstReturnForm;
}

/** An amount of each head of tax. */
export interface GstHeads {
  igst: MoneyString;
  cgst: MoneyString;
  sgst: MoneyString;
}

export interface GstException {
  severity: "BLOCKING" | "WARNING";
  code: string;
  header_id?: UuidString;
  reference?: string;
  message: string;
}

export interface GstExceptionCounts {
  blocking: number;
  warnings: number;
}

// ---------------------------------------------------------------------------
// Several GSTINs
// ---------------------------------------------------------------------------

/** Joins the payload of `commercial.document.draft` and `.update`: which of
 * the workspace's own GSTINs the document belongs to. `auto` takes an earlier
 * one back. */
export interface DocumentGstRegistrationInput {
  tax_registration_id?: UuidString | "auto";
}

export interface GstRegistrationOption {
  registration_id: UuidString;
  registration_number: string;
  is_default: boolean;
}

/** `tax.registration` of a draft's preview; there only when the workspace has
 * several GSTINs. */
export interface DocumentGstRegistration {
  chosen: GstRegistrationOption & {
    source: "original" | "stated" | "codes" | "series" | "settled" | "default";
  };
  options: GstRegistrationOption[];
}

// ---------------------------------------------------------------------------
// The calendar
// ---------------------------------------------------------------------------

export type GstReturnStatus =
  | "NOT_DUE"
  | "DUE_SOON"
  | "DUE_TODAY"
  | "OVERDUE"
  | "PREPARED"
  | "FILED"
  | "SETTLED";

export interface GstCalendarReturn {
  form: GstReturnForm;
  /** `2026-10`, or `2026-Q3` for October to December 2026. */
  period: string;
  period_start: string;
  period_months: 1 | 3;
  starts_on: string;
  ends_on: string;
  /** Null when the rules state no day; `reason` says why. */
  due_on: string | null;
  status: GstReturnStatus;
  reason: "due_rule_missing" | "composition_scheme" | null;
  latest_version: {
    version: number;
    prepared_at: string;
    blocking: number;
    warnings: number;
  } | null;
  filing: {
    version: number;
    arn: string;
    filed_on: string;
    recorded_at: string;
  } | null;
  settlement: { settlement_id: UuidString; payment_date: string } | null;
}

export interface GstCalendarRegistration {
  registration_id: UuidString;
  gstin: string;
  preferences: {
    /** Send back as `expected_version` when saving. */
    version: number;
    frequency: GstFilingFrequency;
    effective_from: string | null;
    /** Nobody has chosen yet, so monthly is assumed. */
    is_default: boolean;
  };
  returns: GstCalendarReturn[];
}

export interface GstCalendar {
  today: string;
  registrations: GstCalendarRegistration[];
}

export interface SaveGstFilingPreferencesInput {
  registration_id: UuidString;
  expected_version: number;
  frequency: GstFilingFrequency;
  /** `YYYY-MM`. */
  effective_from: string;
}

// ---------------------------------------------------------------------------
// A return
// ---------------------------------------------------------------------------

export type GstDocumentKind = "INVOICE" | "CREDIT_NOTE" | "BILL" | "DEBIT_NOTE";
export type GstZeroRateNature = "NIL_RATED" | "EXEMPT" | "NON_GST";

export interface GstReturnRecord {
  /** The GSTR-1 table, such as `4-B2B`. */
  section?: string;
  /** The GSTR-3B row, such as `3.1(a)`. */
  table_3b?: string;
  rate: string;
  nature: "TAXABLE" | GstZeroRateNature;
  reverse_charge: boolean;
  lines: number[];
  taxable: MoneyString;
  tax: GstHeads;
  blocked?: GstHeads;
  unreviewed?: GstHeads;
}

export interface GstReturnDocument {
  header_id: UuidString;
  kind: GstDocumentKind;
  number: string;
  date: string;
  party: string;
  gstin?: string;
  treatment?: string;
  supply_type: string;
  place_of_supply?: string;
  reverse_charge: boolean;
  invoice_value: MoneyString;
  original?: {
    header_id: UuidString;
    number: string;
    date: string;
    gross: MoneyString;
  };
  supplier_ref?: { number: string; date: string };
  records: GstReturnRecord[];
}

export interface GstTableTotal {
  code: string;
  label: string;
  records: number;
  taxable: MoneyString;
  tax: GstHeads;
}

export interface GstHsnRow {
  b2b: boolean;
  hsn: string;
  rate: string;
  uqc: string;
  quantity: string;
  taxable: MoneyString;
  tax: GstHeads;
}

export interface GstSeriesRow {
  kind: GstDocumentKind;
  from: string;
  to: string;
  total: number;
  cancelled: number;
  net: number;
}

/** The tables of a return, worked out now or kept. `documents` and
 * `exceptions` are one page of the whole. */
export interface GstReturnTables {
  registration_id: UuidString;
  gstin: string;
  form: GstReturnForm;
  period: string;
  period_start: string;
  period_months: 1 | 3;
  sections: GstTableTotal[];
  table_3b: GstTableTotal[];
  hsn: GstHsnRow[];
  series: GstSeriesRow[];
  document_count: number;
  documents: GstReturnDocument[];
  exceptions: GstException[];
  exception_counts: GstExceptionCounts;
}

/** What the books give right now; nothing is kept. */
export interface GstReturnPreview extends GstReturnTables {
  stored: false;
}

export type GstTieOutReason =
  | "JOURNAL_IN_ANOTHER_PERIOD"
  | "DOCUMENT_IN_ANOTHER_PERIOD"
  | "VOIDED_DOCUMENT"
  | "DOCUMENT_LEFT_OUT"
  | "OUTSIDE_DOCUMENTS";

export interface GstTieOut {
  holds: boolean;
  /** The ledger is what is reported plus the named items. */
  sides: Array<{
    side: "OUTPUT" | "INPUT";
    ledger: GstHeads;
    reported: GstHeads;
    named_items: GstHeads;
  }>;
  items: Array<{
    side: "OUTPUT" | "INPUT";
    reason: GstTieOutReason;
    header_id?: UuidString;
    reference?: string;
    amount: GstHeads;
  }>;
}

/** Table 4 of a GSTR-3B. */
export interface GstCredit {
  import_of_services: GstHeads;
  reverse_charge: GstHeads;
  other: GstHeads;
  notes: GstHeads;
  blocked: GstHeads;
  reversed: GstHeads;
}

export interface GstLiability {
  output_tax: GstHeads;
  /** Paid in cash only. */
  reverse_charge: GstHeads;
  opening_credit: GstHeads;
  opening_source: "CARRIED" | "RECORDED" | "SMALLER" | "UNKNOWN";
  net_credit: GstHeads;
  credit_available: GstHeads;
  /** Credit of each head, by the head of tax it was set against. */
  set_off: { from_igst: GstHeads; from_cgst: GstHeads; from_sgst: GstHeads };
  cash: GstHeads;
  closing_credit: GstHeads;
}

/** One row of table 3.2. */
export interface GstInterstateRow {
  customer: "UNREGISTERED" | "COMPOSITION";
  place_of_supply: string;
  taxable: MoneyString;
  igst: MoneyString;
}

export type GstItcConditions = Record<keyof typeof GST_ITC_CONDITIONS, boolean>;

/** Everything a person decided about a period. */
export interface GstReviewDecisions {
  sales_complete: boolean;
  purchases_complete: boolean;
  outward_treatments: Record<UuidString, GstZeroRateNature>;
  claim_no_credit: boolean;
  itc_attestation?: {
    conditions: GstItcConditions;
    excluded: Record<UuidString, boolean>;
  };
  supplier_refs: Record<UuidString, { number: string; date: string }>;
  note_links: Record<
    UuidString,
    { ctin: string; number: string; date: string }
  >;
  reverse_charge_credit: Record<UuidString, boolean>;
  opening_credit?: GstHeads;
  voids_acknowledged: Record<UuidString, boolean>;
  /** The digest of the rounding that was accepted. */
  rounding_accepted: Partial<Record<GstReturnForm, string>>;
}

/** What to change: `null` takes a decision back, at any depth. */
export type GstReviewChanges = {
  [K in keyof GstReviewDecisions]?: GstReviewDecisions[K] extends
    | boolean
    | undefined
    ? boolean | null
    : JsonRecord | null;
};

export interface GstReview {
  /** Send back as `expected_version` when reviewing; 0 when nothing was
   * decided. */
  version: number;
  decisions: GstReviewDecisions;
}

export interface GstRounding {
  count: number;
  /** What rounding adds to the money the file states. */
  difference: string;
  /** Accept the rounding by sending this back in `rounding_accepted`. */
  digest: string;
  accepted: boolean;
  rows: Array<{
    table: string;
    row: string;
    field: string;
    exact: string;
    rounded: string;
  }>;
}

export interface GstFileRefusal {
  reference: string;
  reason: string;
}

export interface GstReturnConditions {
  period_ended: boolean;
  due_on: string | null;
  due_date_passed: boolean;
  /** The books changed since: prepare the return again. */
  stale: boolean;
  latest: boolean;
  /** The last day for some of the credit it takes went by before it was
   * filed. */
  credit_out_of_time?: boolean;
}

export interface GstChallan {
  cpin?: string;
  cin?: string;
  bank_reference?: string;
}

export interface GstSettlement {
  settlement_id: UuidString;
  kind: "SETTLEMENT" | "REVERSAL";
  reverses_settlement_id: UuidString | null;
  live: boolean;
  payment_date: string;
  cash_account_id: UuidString | null;
  challans: GstChallan[];
  evidence_ids: UuidString[];
  amounts: GstSettlementAmounts;
  /** Cash paid less cash computed. */
  difference: GstHeads;
  difference_reason: string;
  /** Credit came out of the payable account: there is no input account. */
  input_role_fallback: boolean;
  journal_id: UuidString | null;
  recorded_at: string;
}

export interface GstSettlementAmounts {
  output_tax: GstHeads;
  reverse_charge: GstHeads;
  set_off: GstLiability["set_off"];
  cash_computed: GstHeads;
  cash_paid: GstHeads;
  interest: GstHeads;
  late_fee: GstHeads;
  closing_carry: GstHeads;
}

/** A return that was prepared and kept. */
export interface GstPreparedReturn extends GstReturnTables {
  version: {
    version: number;
    payload_digest: string;
    books_fingerprint: string;
    builder_version: number;
    pack_version: string;
    preparer_kind: "PERSON" | "AUTOMATION";
    automation_id: UuidString | null;
    /** The policy decision it was prepared under, when no person approved it. */
    policy: { decision_id: UuidString; revision: string | null } | null;
    prepared_by: UuidString;
    prepared_at: string;
  };
  nil: boolean;
  tie_out: GstTieOut;
  credit: GstCredit | null;
  interstate: GstInterstateRow[];
  liability: GstLiability | null;
  reconciliation_counts: Partial<Record<Gstr2bOutcome, number>>;
  conditions: GstReturnConditions;
  filing: {
    version: number;
    payload_digest: string;
    arn: string;
    filed_on: string;
    evidence_ids: UuidString[];
    gstr1_filed_elsewhere: boolean;
    notes: string;
    filed_by: UuidString;
    recorded_at: string;
  } | null;
  /** The last day this return can be filed with all the credit it takes. */
  credit_claim_by?: string | null;
  /** Documents cancelled after an earlier return reported them. */
  corrections: Array<{
    header_id: UuidString;
    kind: GstDocumentKind;
    number: string;
    reported_in: string;
    voided_on: string;
    credit: GstHeads;
  }>;
  /** GSTR-3B only: the settlement that stands, and all of them. */
  settlement?: GstSettlement | null;
  settlements?: GstSettlement[];
  review: GstReview;
  rounding: GstRounding;
  file_refusals: GstFileRefusal[];
  ready_to_export: boolean;
  not_ready: string[];
  filing_available: false;
  ready_to_file: false;
}

/** A return nobody has prepared yet. */
export interface GstUnpreparedReturn {
  registration_id: UuidString;
  gstin: string;
  form: GstReturnForm;
  period: string;
  period_start: string;
  period_months: 1 | 3;
  version: null;
  review: GstReview;
  ready_to_export: false;
  not_ready: string[];
  filing_available: false;
  ready_to_file: false;
}

export type GstReturnDetail = GstPreparedReturn | GstUnpreparedReturn;

export interface GstReturnPrepared {
  registration_id: UuidString;
  form: GstReturnForm;
  period: string;
  period_start: string;
  period_months: 1 | 3;
  version: number;
  payload_digest: string;
  books_fingerprint: string;
  exception_counts: GstExceptionCounts;
  nil: boolean;
  /** The books had not changed, so the version there already was stands. */
  unchanged: boolean;
}

export interface GstLiabilityRead {
  registration_id: UuidString;
  gstin: string;
  period: string;
  period_start: string;
  period_months: 1 | 3;
  /** Null until a GSTR-3B is prepared; the rest is then missing. */
  version: number | null;
  interest_and_late_fee: "not_calculated";
  payload_digest?: string;
  table_3b?: GstTableTotal[];
  interstate?: GstInterstateRow[];
  credit?: GstCredit;
  liability?: GstLiability;
  conditions?: GstReturnConditions;
}

// ---------------------------------------------------------------------------
// GSTR-2B
// ---------------------------------------------------------------------------

export type Gstr2bOutcome =
  | "MATCHED"
  | "AMOUNT_MISMATCH"
  | "IN_BOOKS_NOT_IN_2B"
  | "IN_2B_NOT_IN_BOOKS"
  | "ITC_NOT_AVAILABLE"
  /** A bill of an earlier, filed return that no statement has listed yet. */
  | "WAITING_FOR_SUPPLIER"
  /** The last day for taking its credit has passed. */
  | "CREDIT_TIME_LIMIT_PASSED";

export interface Gstr2bRow {
  outcome: Gstr2bOutcome;
  header_id?: UuidString;
  book_number?: string;
  gstin?: string;
  supplier: string;
  /** The supplier's own number and date. */
  reference?: { number: string; date: string };
  kind: "INVOICE" | "DEBIT_NOTE" | "CREDIT_NOTE";
  books?: GstHeads;
  statement?: GstHeads;
  month?: string;
  /** The last day on which a return can take the credit. */
  claim_by?: string;
  claimed: GstHeads;
  reason?: string;
}

export interface Gstr2bReconciliation {
  registration_id: UuidString;
  gstin: string;
  /** The statement's month and the period of the return it belongs to. */
  month: string;
  period: string;
  period_start: string;
  period_months: 1 | 3;
  statement: {
    version: number;
    evidence_id: UuidString;
    raw_sha256: string;
    imported_at: string;
    rows: number;
    complete: boolean;
    unsupported_tables: string[];
  } | null;
  compared_with: "prepared" | "books";
  counts: Partial<Record<Gstr2bOutcome, number>>;
  row_count: number;
  rows: Gstr2bRow[];
  credit: GstCredit | null;
}

/** What to register the uploaded GSTR-2B file as, with `evidence.register`. */
export const GSTR2B_DOCUMENT_TYPE = "GSTR2B_STATEMENT";

export interface ImportGstr2bInput {
  registration_id: UuidString;
  /** `YYYY-MM`. */
  period: string;
  evidence_id: UuidString;
  /** The statement version the person saw; 0 when there was none. */
  expected_version: number;
}

export interface Gstr2bImported {
  registration_id: UuidString;
  period: string;
  version: number;
  rows: number;
  complete: boolean;
  unsupported_tables: string[];
  raw_sha256: string;
  unchanged: boolean;
}

// ---------------------------------------------------------------------------
// Files, filing and payment
// ---------------------------------------------------------------------------

/** `csv` is for a GSTR-1 and `worksheet` for a GSTR-3B. */
export type GstExportFormat = "json" | "csv" | "worksheet";

export interface GstReturnExport {
  registration_id: UuidString;
  gstin: string;
  form: GstReturnForm;
  period: string;
  version: number;
  payload_digest: string;
  /** False with no file at all when anything stands in the way. */
  exported: boolean;
  files: Array<{
    filename: string;
    media_type: string;
    sha256: string;
    content: string;
  }>;
  not_ready: string[];
  exceptions: GstException[];
  file_refusals: GstFileRefusal[];
  rounding: GstRounding;
  /** The published format of a `json` file. */
  format: {
    key: string;
    schema_version: string;
    source_url: string;
    sha256: string;
    note?: string;
    accessed_on: string;
  } | null;
  nil: boolean;
  filing_available: false;
}

export interface MarkGstReturnFiledInput extends GstReturnRef {
  version: number;
  /** The digest of the version the person reviewed. */
  payload_digest: string;
  /** 15 capital letters and digits. */
  arn: string;
  filed_on: string;
  evidence_ids: UuidString[];
  /** For a GSTR-3B whose GSTR-1 is not recorded here. */
  gstr1_filed_elsewhere?: boolean;
  notes?: string;
}

export interface SettleGstReturnInput extends GstPeriodRef {
  payment_date: string;
  /** Left out when credit covered all of the tax. */
  cash_account_id?: UuidString;
  challans?: GstChallan[];
  evidence_ids: UuidString[];
  /** Tax only, reverse charge included. */
  cash_paid: GstHeads;
  interest?: GstHeads;
  interest_account_id?: UuidString;
  late_fee?: GstHeads;
  late_fee_account_id?: UuidString;
  /** Needed when the cash paid is not the cash computed. */
  difference_reason?: string;
}

export interface GstReturnSettled {
  settlement_id: UuidString;
  registration_id: UuidString;
  period: string;
  period_start: string;
  period_months: 1 | 3;
  version: number;
  journal_id: UuidString | null;
  amounts: GstSettlementAmounts;
  difference: GstHeads;
  input_role_fallback: boolean;
}

export interface ReverseGstSettlementInput extends GstPeriodRef {
  settlement_id: UuidString;
  reversal_date: string;
  reason: string;
}

/** What each reason in `not_ready` means, in the order a person would deal
 * with them. */
export const GST_NOT_READY: Record<string, string> = {
  not_prepared: "Prepare the return",
  gstin_invalid: "Correct the GSTIN of this registration",
  return_rules_missing: "The tax pack has no rules for this return",
  period_not_ended: "The period has not ended",
  not_the_latest_version: "A newer version was prepared",
  stale: "The books changed, so prepare it again",
  sales_not_confirmed: "Confirm that every sale is recorded",
  purchases_not_confirmed: "Confirm that every purchase is recorded",
  blocking_exceptions: "Resolve the problems in the return",
  credit_time_limit_passed: "Leave out the credit whose last day has passed",
  file_not_possible: "Some rows cannot be put in the file",
  rounding_not_accepted: "Accept the rounding to two decimals",
  format_not_supported: "The tax pack names a newer file format",
};

/** The words for `not_ready`; a reason this client does not know stays as the
 * server sent it. */
export function gstNotReadyWords(reasons: readonly string[]): string[] {
  return reasons.map((reason) => GST_NOT_READY[reason] ?? reason);
}

export function isGstReturnPrepared(
  detail: GstReturnDetail,
): detail is GstPreparedReturn {
  return detail.version !== null;
}

// ---------------------------------------------------------------------------
// calls
// ---------------------------------------------------------------------------

export interface GstPage {
  offset?: number;
  /** At most 500. */
  limit?: number;
}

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
  return done.receipt.result as T;
}

export const gstReturnsApi = {
  /** The GSTIN documents use when nothing on them says otherwise. */
  setDefaultRegistration: (
    registrationId: UuidString,
    key: string,
    options: CallOptions = {},
  ) =>
    run<{ registration_id: UuidString; is_default: true }>(
      "tax.registration.set_default",
      { registration_id: registrationId },
      key,
      options,
    ),
  /** Give a number series to one GSTIN, or with `null` back to all. */
  assignSeries: (
    input: { series_id: UuidString; registration_id: UuidString | null },
    key: string,
    options: CallOptions = {},
  ) =>
    run<{ series_id: UuidString; registration_id: UuidString | null }>(
      "tax.registration.assign_series",
      input,
      key,
      options,
    ),

  /** From and to are `YYYY-MM-DD`; both have defaults around today. */
  calendar: (
    params: {
      from?: string;
      to?: string;
      registration_id?: UuidString;
    } = {},
    options: CallOptions = {},
  ) => read<GstCalendar>("calendar", { ...params }, options),
  savePreferences: (
    input: SaveGstFilingPreferencesInput,
    key: string,
    options: CallOptions = {},
  ) =>
    run<{
      registration_id: UuidString;
      version: number;
      frequency: GstFilingFrequency;
      effective_from: string;
    }>("tax.filing.preferences.save", input, key, options),

  preview: (params: GstReturnRef & GstPage, options: CallOptions = {}) =>
    read<GstReturnPreview>("return-preview", { ...params }, options),
  /** The latest version, or the one named. */
  detail: (
    params: GstReturnRef & GstPage & { version?: number },
    options: CallOptions = {},
  ) => read<GstReturnDetail>("return", { ...params }, options),
  prepare: (
    input: GstReturnRef & { expected_version: number },
    key: string,
    options: CallOptions = {},
  ) => run<GstReturnPrepared>("tax.return.prepare", input, key, options),
  review: (
    input: GstPeriodRef & {
      expected_version: number;
      changes: GstReviewChanges;
    },
    key: string,
    options: CallOptions = {},
  ) =>
    run<{
      registration_id: UuidString;
      period: string;
      period_start: string;
      period_months: 1 | 3;
      version: number;
      decisions_digest: string;
      changed: string[];
    }>("tax.return.review", input, key, options),

  importGstr2b: (
    input: ImportGstr2bInput,
    key: string,
    options: CallOptions = {},
  ) => run<Gstr2bImported>("tax.gst.gstr2b.import", input, key, options),
  gstr2b: (
    params: {
      registration_id: UuidString;
      period: string;
      version?: number;
    } & GstPage,
    options: CallOptions = {},
  ) => read<Gstr2bReconciliation>("gstr2b", { ...params }, options),
  liability: (params: GstPeriodRef, options: CallOptions = {}) =>
    read<GstLiabilityRead>("liability", { ...params }, options),

  /** A download: nothing is sent anywhere. */
  exportFiles: (
    params: GstReturnRef & { version?: number; format?: GstExportFormat },
    options: CallOptions = {},
  ) => read<GstReturnExport>("return-export", { ...params }, options),
  markFiled: (
    input: MarkGstReturnFiledInput,
    key: string,
    options: CallOptions = {},
  ) =>
    run<{
      registration_id: UuidString;
      form: GstReturnForm;
      period: string;
      period_start: string;
      period_months: 1 | 3;
      version: number;
      payload_digest: string;
      arn: string;
      filed_on: string;
      gstr1_filed_elsewhere: boolean;
    }>("tax.return.mark_filed", input, key, options),
  settle: (
    input: SettleGstReturnInput,
    key: string,
    options: CallOptions = {},
  ) => run<GstReturnSettled>("tax.return.settle", input, key, options),
  reverseSettlement: (
    input: ReverseGstSettlementInput,
    key: string,
    options: CallOptions = {},
  ) =>
    run<{
      settlement_id: UuidString;
      reverses_settlement_id: UuidString;
      registration_id: UuidString;
      period: string;
      journal_id: UuidString | null;
    }>("tax.return.settlement.reverse", input, key, options),
};
