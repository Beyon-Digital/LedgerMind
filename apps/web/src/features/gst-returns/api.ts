//! What the GST return screens share: addresses, cache keys, the words for what
//! the server calls things, and the sentence for each refusal. Problems found
//! in a return come from the server in words already.

import {
  ApiError,
  GST_STATES,
  unwrapV2Read,
  requestJson,
  type GstHeads,
  type GstPeriodRef,
  type GstReturnForm,
  type GstReturnRef,
  type GstReturnStatus,
  type GstTieOutReason,
  type Gstr2bOutcome,
  type JsonValue,
} from "@finops/api-client";

import { formatDate } from "../../lib/dates";
import { workspaceKeys } from "../../lib/query";
import { queryError } from "../../lib/ui-hooks";
import { getDocumentHeader } from "../money-in/api";
import { documentPath } from "../money-in/kinds";

export const TAX_HREF = "/app/tools/tax";
const RETURNS_HREF = `${TAX_HREF}/returns`;

export const FORM_WORDS: Record<GstReturnForm, string> = { GSTR1: "GSTR-1", GSTR3B: "GSTR-3B" };

const periodSlug = (ref: GstPeriodRef) =>
  ref.period_months === 3 ? `${ref.period_start}-quarter` : ref.period_start;

export const returnHref = (ref: GstReturnRef): string =>
  `${RETURNS_HREF}/${encodeURIComponent(ref.registration_id)}/${ref.form.toLowerCase()}/${periodSlug(ref)}`;

/** GSTR-2B comes a month at a time, whatever the filing frequency. */
export const statementHref = (registrationId: string, month: string): string =>
  `${RETURNS_HREF}/${encodeURIComponent(registrationId)}/gstr2b/${month}`;

export type ReturnRoute =
  | { kind: "return"; ref: GstReturnRef }
  | { kind: "statement"; registrationId: string; month: string };

/** The return an address names, or nothing when it names none. */
export function returnRoute(path: string): ReturnRoute | null {
  const match =
    /^\/app\/tools\/tax\/returns\/([^/]+)\/(gstr1|gstr3b|gstr2b)\/(\d{4}-(?:0[1-9]|1[0-2]))(-quarter)?$/.exec(
      path,
    );
  if (!match) return null;
  const registrationId = decodeURIComponent(match[1]!);
  const month = match[3]!;
  if (match[2] === "gstr2b") return match[4] ? null : { kind: "statement", registrationId, month };
  return {
    kind: "return",
    ref: {
      registration_id: registrationId,
      form: match[2] === "gstr1" ? "GSTR1" : "GSTR3B",
      period_start: month,
      period_months: match[4] ? 3 : 1,
    },
  };
}

export const gstKeys = {
  all: (tenant: string) => [...workspaceKeys.tax(tenant), "returns"] as const,
  calendar: (tenant: string, registration = "all") =>
    [...gstKeys.all(tenant), "calendar", registration] as const,
  one: (tenant: string, ref: GstReturnRef) =>
    [
      ...gstKeys.all(tenant),
      "one",
      ref.registration_id,
      ref.form,
      ref.period_start,
      ref.period_months,
    ] as const,
  statement: (tenant: string, registrationId: string, month: string) =>
    [...gstKeys.all(tenant), "gstr2b", registrationId, month] as const,
};

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/** The months of a period, `YYYY-MM`, first to last. */
export function monthsOf(start: string, count: number): string[] {
  const [year, month] = start.split("-").map(Number) as [number, number];
  return Array.from({ length: count }, (_, index) => {
    const at = month - 1 + index;
    return `${year + Math.floor(at / 12)}-${String((at % 12) + 1).padStart(2, "0")}`;
  });
}

/** A date with its year: a limit a year away must not read as this year's. */
export const dayWords = (iso: string): string => formatDate(iso, { dateStyle: "medium" }) ?? iso;

/** `Oct 2026`. */
export const monthWords = (month: string): string =>
  `${MONTHS[Number(month.slice(5, 7)) - 1] ?? month} ${month.slice(0, 4)}`;

/** `Oct 2026`, or `Oct to Dec 2026` for a quarter: one never crosses a year. */
export function periodWords(ref: Pick<GstPeriodRef, "period_start" | "period_months">): string {
  if (ref.period_months === 1) return monthWords(ref.period_start);
  const last = monthsOf(ref.period_start, 3)[2]!;
  return `${monthWords(ref.period_start).slice(0, 3)} to ${monthWords(last)}`;
}

/** `27AAACM5586C1Z6 · Maharashtra`. */
export function gstinWords(gstin: string): string {
  const state = GST_STATES.find((entry) => entry.code === gstin.slice(0, 2));
  return state ? `${gstin} · ${state.name}` : gstin;
}

export const STATUS_WORDS: Record<GstReturnStatus, string> = {
  NOT_DUE: "Not due yet",
  DUE_SOON: "Due soon",
  DUE_TODAY: "Due today",
  OVERDUE: "Overdue",
  PREPARED: "Prepared",
  FILED: "Filed",
  SETTLED: "Paid",
};

export const OUTCOME_WORDS: Record<Gstr2bOutcome, string> = {
  WAITING_FOR_SUPPLIER: "Waiting for the supplier",
  CREDIT_TIME_LIMIT_PASSED: "Last day has passed",
  AMOUNT_MISMATCH: "Tax does not agree",
  IN_BOOKS_NOT_IN_2B: "In your books, not in GSTR-2B",
  IN_2B_NOT_IN_BOOKS: "In GSTR-2B, not in your books",
  ITC_NOT_AVAILABLE: "No credit available",
  MATCHED: "Matched",
};

export const TIE_OUT_WORDS: Record<GstTieOutReason, string> = {
  JOURNAL_IN_ANOTHER_PERIOD: "Posted in another period",
  DOCUMENT_IN_ANOTHER_PERIOD: "Reported in another period",
  VOIDED_DOCUMENT: "Cancelled document",
  DOCUMENT_LEFT_OUT: "Document left out of the return",
  OUTSIDE_DOCUMENTS: "Posted without a document",
};

export const HEADS = [
  { key: "igst", label: "IGST" },
  { key: "cgst", label: "CGST" },
  { key: "sgst", label: "SGST" },
] as const satisfies ReadonlyArray<{ key: keyof GstHeads; label: string }>;

const isZero = (amount: string) => /^-?0*(\.0*)?$/.test(amount.trim());
export const noTax = (heads: GstHeads | undefined): boolean =>
  !heads || HEADS.every(({ key }) => isZero(heads[key]));

/** Refusals, by the server's reason. */
const REFUSALS: ReadonlyArray<readonly [RegExp, string]> = [
  [/person_required/, "Only a person signed in to the app can do this."],
  [/capability:|SCOPE|not_allowed/, "Your role here can’t do this."],
  [/period_filed/, "This period is already recorded as filed."],
  [/already_filed/, "This return is already recorded as filed."],
  [/period_not_a_filing_period/, "You file quarterly, so this month has no return of its own."],
  [/period_too_large/, "This period has too many documents to prepare here."],
  [/registration_not_active/, "This GST registration is turned off."],
  [/composition/i, "A composition registration does not file these returns."],
  [/version_stale/, "The books changed since this was prepared. Prepare it again."],
  [/version_blocked/, "This return still has problems to resolve."],
  [/payload_digest_mismatch/, "A newer version was prepared. Check it before you record a filing."],
  [/credit_time_limit_passed/, "The last day for some of its credit has passed. Leave that out."],
  [/gstr1_not_recorded/, "GSTR-1 for this period is not recorded here. Say if you filed it."],
  [/evidence_redacted/, "That document’s contents were removed. Attach another."],
  [/not_filed/, "Record the filing first."],
  [/already_settled/, "The payment for this return is already recorded."],
  [/already_reversed/, "That payment is already undone."],
  [/difference_reason_required/, "Say why the amount paid is not the amount worked out."],
  [/payable_account_not_mapped/, "The registration has no account for this tax. Check Tax setup."],
  [/book_is_not_the_tax_book|book_unresolved/, "Record this in your main books."],
  [/cess_unsupported/, "Cess is not handled here."],
  [/period_closed|PERIOD_CLOSED|no_open_period/, "The books are closed on that date."],
  [/gstr2b_not_json/, "That is not a GSTR-2B JSON file. Download the JSON from the portal."],
  [/gstr2b_other_gstin/, "That file is for another GSTIN."],
  [/gstr2b_other_period/, "That file is for another month."],
  [/gstr2b_(file_too_large|too_many_rows)/, "That file is too large to read here."],
  [/gstr2b_format_not_supported/, "That file is in a format this version does not read."],
  [
    /gstr2b_fields_unknown|gstr2b_date_invalid/,
    "Part of that file could not be read, so none of it was kept.",
  ],
  [/gstr2b_/, "That file could not be read. Download it again from the portal."],
  [
    /series_of_another_registration/,
    "That number series already numbered documents of another GSTIN.",
  ],
  [/same PAN/, "The GSTINs of one company carry the same PAN."],
];

/** A new version, review or statement came first. */
export const movedOn = (error: unknown): boolean =>
  error instanceof ApiError &&
  (error.code === "VERSION_CONFLICT" || (error.status === 409 && !error.code));

export function gstMessage(error: unknown): string {
  if (movedOn(error)) return "Someone changed this since you opened it. Reload and try again.";
  const text = error instanceof ApiError ? `${error.code ?? ""} ${error.message}` : "";
  const known = REFUSALS.find(([pattern]) => pattern.test(text));
  if (known) return known[1];
  const words = queryError(error);
  // The server's own sentence stands; a bare code says nothing to a person.
  return /\s/.test(words) ? words : "That could not be done. Try again.";
}

/** Where a document of the books is shown. A bill's screen goes by the bill's
 * own id, so that is looked up. */
export async function documentScreen(headerId: string): Promise<string> {
  const header = await getDocumentHeader(headerId);
  if (!header) throw new Error("That document is no longer here.");
  if (header.kind !== "BILL") return documentPath(header.kind, headerId);
  const bill = unwrapV2Read<{ bill_id: string } | null>(
    await requestJson<JsonValue>(
      `/api/v2/finance/reads/payables/get_bill_by_header?header_id=${encodeURIComponent(headerId)}`,
    ),
  );
  if (!bill) throw new Error("That bill has no page of its own.");
  return `/app/money/bills/${encodeURIComponent(bill.bill_id)}`;
}
