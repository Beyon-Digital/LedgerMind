//! India's tax in plain words: whether a purchase line's GST can be claimed,
//! who pays the GST under reverse charge, what is withheld, and a sentence for
//! every refusal of these rules. Nothing here adds money up beyond exact text.

import type {
  CompositionCategory,
  DeducteeKind,
  GstScheme,
  IndiaDraftTaxHeader,
  LineInputCredit,
  WithholdingRateSource,
} from "./india-tax";
import { scaledMoney, sumMoney } from "./money";
import type {
  DraftTaxPreview,
  DraftTaxPreviewLine,
  TaxRegistration,
} from "./tax-v2";

// ---------------------------------------------------------------------------
// who sees any of this
// ---------------------------------------------------------------------------

export const INDIA_GST_PACK = "in-gst";
export const INDIA_WITHHOLDING_PACK = "in-tds";
/** The first version of India's GST rules that decides input credit. */
const CREDIT_RULES_SINCE = "2026.3.0";

/** The workspace's active GST registrations, its default first. */
export function activeGstRegistrations(
  registrations: readonly TaxRegistration[] | undefined,
): TaxRegistration[] {
  const active = (registrations ?? []).filter(
    (r) => r.is_active && r.pack_id === INDIA_GST_PACK,
  );
  return [
    ...active.filter((r) => r.is_default),
    ...active.filter((r) => !r.is_default),
  ];
}

/** The one documents use when nothing on them says otherwise, or `null`. */
export function activeGstRegistration(
  registrations: readonly TaxRegistration[] | undefined,
): TaxRegistration | null {
  return activeGstRegistrations(registrations)[0] ?? null;
}

/** Whether India's controls show: an India registration is active, and the
 * answer is in. Never while loading, so nothing flashes for anyone else. */
export function indiaControlsVisible(query: {
  isSuccess: boolean;
  data?: { registrations: readonly TaxRegistration[] };
}): boolean {
  return (
    query.isSuccess &&
    (query.data?.registrations.some(
      (r) =>
        r.is_active &&
        (r.pack_id === INDIA_GST_PACK || r.pack_id === INDIA_WITHHOLDING_PACK),
    ) ??
      false)
  );
}

/** Whether the rules a registration uses decide input credit at all. */
export function checksInputCredit(registration: TaxRegistration): boolean {
  const parts = (version: string) =>
    version.split(".").map((p) => Number.parseInt(p, 10) || 0);
  const has = parts(registration.pack_version);
  const since = parts(CREDIT_RULES_SINCE);
  for (let i = 0; i < since.length; i++) {
    const difference = (has[i] ?? 0) - (since[i] ?? 0);
    if (difference !== 0) return difference > 0;
  }
  return true;
}

// ---------------------------------------------------------------------------
// input credit
// ---------------------------------------------------------------------------

const BLOCKED_WORDS: Record<string, string> = {
  motor_vehicles: "17(5) motor vehicles",
  food_beverages_catering: "17(5) food, drinks and catering",
  health_beauty_cosmetic: "17(5) health, beauty and cosmetic treatment",
  immovable_property_construction: "17(5) construction of property",
  composition_taxpayer: "composition scheme",
};

function reasonWords(code: string): string {
  return BLOCKED_WORDS[code] ?? code.replace(/_/g, " ");
}

export interface CreditView {
  label: string;
  icon: "check" | "blocked" | "alert";
  /** The line's GST becomes part of what it cost. */
  toCost: boolean;
  /** What is missing, when nobody could review it. */
  missing: string | null;
  /** The person's reason, when they changed the answer. */
  reason: string | null;
}

/** One line's credit in words, or `null` when nothing was decided for it. */
export function creditView(
  credit: LineInputCredit | null | undefined,
): CreditView | null {
  if (!credit) return null;
  const reason = credit.overridden ? credit.override_reason : null;
  switch (credit.eligibility) {
    case "ELIGIBLE":
      return {
        label: "Eligible credit",
        icon: "check",
        toCost: false,
        missing: null,
        reason,
      };
    case "INELIGIBLE":
      return {
        label:
          credit.reason && !credit.overridden
            ? `Not creditable: ${reasonWords(credit.reason)}`
            : "Not creditable",
        icon: "blocked",
        toCost: true,
        missing: null,
        reason,
      };
    case "UNREVIEWED":
      return {
        label: "Not reviewed: posted to cost",
        icon: "alert",
        toCost: true,
        missing: "Its HSN or SAC code is missing, or too short to tell.",
        reason: null,
      };
  }
}

/** The GST of one purchase line: what the supplier charges and what the
 * business owes on it itself. */
export function lineGst(line: DraftTaxPreviewLine): string {
  return sumMoney([line.tax, line.self_assessed]).replace(/,/g, "");
}

function hasTax(line: DraftTaxPreviewLine): boolean {
  return scaledMoney(lineGst(line)) !== 0n;
}

/** Whether a line has GST that will go to cost. */
export function lineGoesToCost(line: DraftTaxPreviewLine): boolean {
  return hasTax(line) && (creditView(line.input_credit)?.toCost ?? false);
}

/** GST that becomes cost without a person having said so. */
export function lineCreditUndecided(line: DraftTaxPreviewLine): boolean {
  return lineGoesToCost(line) && !line.input_credit?.overridden;
}

export interface CreditSplit {
  /** Exact text: GST that can be claimed, and GST that becomes cost. */
  credit: string;
  cost: string;
  costLines: number;
}

/** How a purchase's GST divides, or `null` when no line was decided. */
export function creditSplit(preview: DraftTaxPreview): CreditSplit | null {
  const decided = preview.lines.filter((l) => l.input_credit && hasTax(l));
  if (decided.length === 0) return null;
  const toCost = decided.filter(lineGoesToCost);
  const total = (lines: DraftTaxPreviewLine[]) =>
    sumMoney(lines.map(lineGst)).replace(/,/g, "");
  return {
    credit: total(decided.filter((l) => !lineGoesToCost(l))),
    cost: total(toCost),
    costLines: toCost.length,
  };
}

// ---------------------------------------------------------------------------
// reasons
// ---------------------------------------------------------------------------

/** The fewest characters of a reason for changing what the rules decided. */
export const STATED_REASON_MIN = 10;
const STATED_REASON_MAX = 500;

export function statedReasonError(reason: string): string | null {
  const length = [...reason.trim()].length;
  if (length === 0) return "Say why.";
  if (length < STATED_REASON_MIN)
    return `Use at least ${STATED_REASON_MIN} characters.`;
  if (length > STATED_REASON_MAX)
    return `Use ${STATED_REASON_MAX} characters or fewer.`;
  return null;
}

// ---------------------------------------------------------------------------
// withholding and the composition scheme
// ---------------------------------------------------------------------------

/** `2.5000` as `2.5%`, `20` as `20%`. Text in, text out. */
export function ratePercent(rate: string): string {
  return `${rate.includes(".") ? rate.replace(/0+$/, "").replace(/\.$/, "") : rate}%`;
}

export const COMPOSITION_LABELS: Record<CompositionCategory, string> = {
  MANUFACTURER: "Manufacturer",
  TRADER: "Trader",
  RESTAURANT: "Restaurant",
  SERVICES: "Services",
};

export function schemeWords(
  scheme: GstScheme,
  category: CompositionCategory | null,
): string {
  if (scheme === "REGULAR") return "Regular";
  return category
    ? `Composition, ${COMPOSITION_LABELS[category].toLowerCase()}`
    : "Composition";
}

export const DEDUCTEE_LABELS: Record<DeducteeKind, string> = {
  INDIVIDUAL_HUF: "Individual or HUF",
  OTHER: "Company or other",
};

export function rateSourceWords(
  source: WithholdingRateSource,
  certificate: string | null = null,
): string {
  switch (source) {
    case "CERTIFICATE":
      return certificate
        ? `Rate from certificate ${certificate}`
        : "Rate from a certificate";
    case "NO_PAN":
      return "Higher rate: no PAN";
    case "DEDUCTEE_KIND":
      return "Usual rate";
  }
}

/** Whether a draft has something about its tax a person should see before it is
 * saved: GST that goes to cost undecided, or tax withheld from the supplier. */
export function needsTaxReview(preview: DraftTaxPreview): boolean {
  const withholding: IndiaDraftTaxHeader["withholding"] | undefined =
    preview.tax.withholding;
  return (
    preview.lines.some(lineCreditUndecided) ||
    (withholding != null && withholding.section !== null)
  );
}

// ---------------------------------------------------------------------------
// refusals
// ---------------------------------------------------------------------------

const lineOf = (detail: string | undefined) =>
  detail && /^\d+$/.test(detail) ? `Line ${detail}` : "A line";

const REFUSALS: Record<string, (first?: string, second?: string) => string> = {
  itc_override_reason_required: (n) =>
    `${lineOf(n)}: say why its credit changes, in at least ${STATED_REASON_MIN} characters.`,
  itc_override_on_sale: () => "Input credit applies to purchases only.",
  itc_override_under_composition: (n) =>
    `${lineOf(n)}: no GST can be claimed under the composition scheme. Remove the change.`,
  itc_override_requires_pack_upgrade: (n) =>
    `${lineOf(n)}: update the GST registration in Taxes before changing its credit.`,
  reverse_charge_reason_required: () =>
    `Say why the reverse charge changes, in at least ${STATED_REASON_MIN} characters.`,
  reverse_charge_requires_pack_upgrade: () =>
    "Update the GST registration in Taxes to use reverse charge.",
  tax_input_person_only: () => "Only a person can change this.",
  withholding_not_enabled: () => "No withholding sections are set up.",
  withholding_needs_a_party: () => "Choose who this is for first.",
  withholding_on_bills_only: () => "Tax is withheld on bills only.",
  collection_on_invoices_only: () => "Tax is collected on invoices only.",
  withholding_reason_required: () =>
    `Say why nothing is withheld, in at least ${STATED_REASON_MIN} characters.`,
  withholding_section_not_in_force: (name) =>
    `${name ? `Section ${name}` : "That section"} does not apply on this date. Choose another.`,
  withholding_section_unknown: () => "That section is not set up.",
  withholding_foreign_currency: () =>
    "Tax can be withheld on rupee documents only.",
  withholding_exceeds_document: () =>
    "The tax withheld is more than the bill. Lower the earlier amount.",
  withholding_still_used: () =>
    "A bill uses the tax withheld on this advance. Void that bill first.",
  withheld_exceeds_outstanding: () =>
    "The cash and the tax withheld are more than what is owed.",
  withholding_on_bill_payment: () =>
    "The bill already withheld its tax. Pay it without a section.",
  withholding_needs_a_target: () => "Choose the invoice it was deducted from.",
  withheld_amount_invalid: () =>
    "Enter the tax deducted as an amount above zero.",
  certificate_ref_invalid: () =>
    "Use 63 characters or fewer for the certificate.",
  withholding_rate_leaves_nothing: () =>
    "That section’s rate leaves nothing to pay.",
  catch_up_base_invalid: () => "Enter the earlier amount as a number.",
  catch_up_exceeds_not_withheld: () =>
    "The earlier amount is more than what had no tax withheld.",
  composition_inter_state: () =>
    "Sales to another state cannot be issued under the composition scheme.",
  composition_tax_charged: () =>
    "GST cannot be charged under the composition scheme. Remove the tax from the lines.",
  composition_category_required: () => "Choose the kind of business.",
  composition_category_not_expected: () =>
    "The regular scheme has no kind of business.",
  scheme_backdated: () =>
    "Documents were issued on or after that date. Choose a later one.",
  scheme_requires_pack_upgrade: () =>
    "Update the GST registration in Taxes to use the composition scheme.",
  effective_from_invalid: () => "Enter a valid date.",
  registration_not_active: () => "That registration is turned off.",
  registration_not_india_gst: () => "That is not a GST registration.",
  registration_gstin_invalid: () =>
    "The registration has no valid GSTIN. Turn it off and enable it with one.",
  state_code_mismatch: (state) =>
    `The state must match the GSTIN${state ? ` (${state})` : ""}.`,
  pincode_invalid: () => "Enter the six-digit PIN code.",
  phone_invalid: () => "Enter a phone number of 6 to 12 digits.",
  email_invalid: () => "Enter a valid email address.",
  legal_name_invalid: () => "Enter the legal name, up to 100 characters.",
  address1_invalid: () => "Enter the address, up to 100 characters.",
  trade_name_invalid: () => "Use 100 characters or fewer.",
  address2_invalid: () => "Use 100 characters or fewer.",
  place_invalid: () => "Enter the city or town, up to 50 characters.",
  hsn_heading_unknown: () =>
    "That HSN code is not in the list. Search for the right one.",
  invalid_hsn_sac: () => "Use 4, 6 or 8 digits.",
  supplier_gstin_invalid: () =>
    "That is not a valid GSTIN. Check it against the invoice.",
  supplier_gstin_is_your_own: () =>
    "That is your own GSTIN. Enter the supplier’s, from their invoice.",
  supplier_invoice_number_invalid: () =>
    "Enter the invoice number, up to 100 characters.",
  supplier_invoice_date_after_claim: () =>
    "The invoice is dated after the claim. Check its date.",
  itc_override_needs_supplier_invoice: () =>
    "To claim this GST, enter the supplier’s GSTIN, invoice number and date.",
  hsn_on_service: () => "An HSN code is for goods. Choose a SAC code.",
  sac_on_goods: () => "A SAC code is for services. Choose an HSN code.",
  sac_unknown: () =>
    "That SAC code is not in the list. Search for the right one.",
  tax_category_not_resolvable: () =>
    "No active GST rate uses that category. Choose another.",
  gst_uqc_unknown: () => "Choose a unit from the GST list.",
  too_many_certificates: () => "Too many certificates.",
  quarter_invalid: () => "Choose a quarter.",
  tax_code_of_another_registration: (n, code) =>
    `${lineOf(n)}: ${code ? `${code} is` : "that is"} a code of another of your GSTINs. Choose one of this document’s.`,
  tax_registration_not_active: () =>
    "That GSTIN is turned off. Choose another.",
  tax_registration_invalid: () => "That is not one of your GSTINs.",
  tax_registration_of_original: () =>
    "It belongs to the GSTIN of the document it corrects.",
  series_of_another_registration: () =>
    "That number series belongs to another of your GSTINs.",
};

/** The sentence for a refusal of these rules found anywhere in `text`, or
 * `null` when it is about something else. */
export function indiaTaxRefusal(
  text: string | null | undefined,
): string | null {
  if (!text) return null;
  for (const match of text.matchAll(
    /([a-z][a-z0-9_]+)(?::([^\s:,;]+))?(?::([^\s,;]+))?/g,
  )) {
    const words = REFUSALS[match[1] ?? ""];
    if (words) return words(match[2], match[3]);
  }
  return null;
}
