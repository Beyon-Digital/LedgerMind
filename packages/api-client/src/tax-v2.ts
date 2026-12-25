import { financeV2Api, unwrapV2Read } from "./finance-v2";
import type { JsonRecord, JsonValue } from "./finance-v2";
import { requestJson } from "./http";
import type { DocumentGstRegistration } from "./gst-returns";
import type { IndiaDraftTaxHeader, LineInputCredit } from "./india-tax";
import type { CallOptions } from "./http";

/** Taxpayer kind is independent of the signed-in user's access role. */
export type TaxEntityKind =
  | "PERSONAL"
  | "SOLE_PROPRIETOR"
  | "COMPANY"
  | "PARTNERSHIP"
  | "NONPROFIT";

export interface TaxRuleComponent {
  name: string;
  /** Exact decimal percentage string; never a JavaScript number. */
  rate: string;
  account_number: string;
  compound?: boolean;
}

export interface TaxRuleDefinition {
  code: string;
  name: string;
  jurisdiction: string;
  inclusive: boolean;
  components: TaxRuleComponent[];
  effective_from?: string | null;
  effective_to?: string | null;
}

export interface TaxProfileCode extends TaxRuleDefinition {
  id: string | null;
  is_active: boolean;
  pack_id?: string;
  pack_version?: string;
  registration_id?: string;
}

export interface TaxEngine {
  plugin_id: string;
  plugin_version: string;
  name: string;
  jurisdiction: string;
  tax_category: "TRANSACTION_TAX" | "CUSTOM_PERCENTAGE";
  readiness: "REVIEW_REQUIRED" | "UNSUPPORTED" | "CUSTOM_RULES_REQUIRED";
  reason: string;
  approximate: boolean;
  code_count: number;
  source_refs: string[];
  /** What the business's registration number is called here (GSTIN, VAT ID). */
  registration_label?: string;
}

export interface TaxCatalogQuery {
  country: string;
  entity_kind: TaxEntityKind;
  /** Explicit YYYY-MM-DD makes catalog resolution reproducible. */
  as_of: string;
}

export interface TaxCatalog extends TaxCatalogQuery {
  entity_kinds: TaxEntityKind[];
  engines: TaxEngine[];
  filing_available: false;
  income_tax_available: false;
  can_configure: boolean;
}

export interface SaveTaxProfileInput {
  country: string;
  entity_kind: TaxEntityKind;
  period_start: string;
  period_end: string;
  jurisdiction?: string | null;
  plugin_id?: string | null;
  plugin_version?: string | null;
  /** 0 for initial setup, then the last server-returned revision. */
  expected_version: number;
  source_refs?: string[];
  /** Only accepted for custom-rules@1; at least one source ref is required. */
  custom_codes?: TaxRuleDefinition[];
  /** Filing identity recorded on the registration a bundled plugin enables. */
  registration_number?: string | null;
}

/** An account a pack needs in the chart, by the role its codes post to. */
export interface TaxAccountRole {
  role: string;
  suggested_number: string;
  suggested_name: string;
  account_type: string;
}

/** A pack family offered to this workspace, with its active jurisdictions. */
export interface TaxPack {
  pack_id: string;
  version: string;
  display_name: string;
  registration_label: string;
  registration_hint: string | null;
  notes: string | null;
  /** Statewide or base rates only; combined or local rates may differ. */
  approximate: boolean;
  /** The accounts this version posts to, by role. */
  account_roles: TaxAccountRole[];
  jurisdictions: Array<{
    id: string;
    name: string;
    code_count: number;
    codes: string[];
  }>;
}

/** One enabled (or disabled) tax registration. */
export interface TaxRegistration {
  id: string;
  pack_id: string;
  pack_version: string;
  jurisdiction: string;
  registration_number: string;
  /** The account number each pack role was given when the registration was enabled or last updated. */
  account_map: Record<string, string>;
  is_active: boolean;
  display_name: string | null;
  registration_label: string | null;
  active_code_count: number;
  enabled_at: string;
  disabled_at: string | null;
  upgraded_from_version: string | null;
  /** What the names of this registration's tax codes end with, such as `-29`;
   * empty for the first registration of a pack. */
  code_suffix?: string;
  /** The one a document uses when nothing on it says otherwise. */
  is_default?: boolean;
  /** A newer active pack version exists; `upgrade` moves the registration to it. */
  update_available: boolean;
}

export interface EnableTaxRegistrationInput {
  pack_id: string;
  jurisdiction: string;
  registration_number?: string;
}

export interface TaxProfile {
  entity_id: string;
  version: number;
  country: string;
  entity_kind: TaxEntityKind;
  period_start: string;
  period_end: string;
  jurisdiction: string;
  plugin_id: string | null;
  plugin_version: string | null;
  calculator_version: string;
  status: "DRAFT";
  readiness: "NEEDS_RULES" | "REVIEW_REQUIRED";
  source_refs: string[];
  codes: TaxProfileCode[];
  snapshot_digest: string;
  created_at: string;
  created_by: string;
}

export interface TaxPreviewQuery {
  profile_version: number;
  code: string;
  amount: string;
  document_date: string;
  mode?: "EXCLUSIVE" | "INCLUSIVE";
}

export interface TaxPreviewResult {
  entity_id: string;
  profile_version: number;
  snapshot_digest: string;
  plugin_id: string | null;
  plugin_version: string | null;
  calculator_version: string;
  document_date: string;
  status: "DRAFT";
  requires_review: true;
  source_refs: string[];
  calculation: {
    code: string;
    mode: "EXCLUSIVE" | "INCLUSIVE";
    base_amount: string;
    tax_amount: string;
    gross_amount: string;
    components: Array<{
      name: string;
      rate: string;
      account_number: string;
      tax_amount: string;
    }>;
  };
}

/** Query for the tax report. Both dates are inclusive `YYYY-MM-DD` accounting dates. */
export interface TaxReportQuery {
  start: string;
  end: string;
  /** Only tax attributed to this tax registration. */
  registration_id?: string;
  /** Only tax in this jurisdiction (for example `IN` or `US-CA`). */
  jurisdiction?: string;
}

/** One tax code's totals. Every amount is an exact four-decimal string, and a
 * credit note, a debit note or a void reduces the totals, so they can be negative. */
export interface TaxReportRow {
  tax_code: string;
  /** Null when no jurisdiction is recorded for the code. */
  jurisdiction: string | null;
  taxable_base: string;
  tax_collected: string;
  tax_paid: string;
  /** `tax_collected` minus `tax_paid`. */
  net_payable: string;
}

export interface TaxReport {
  start: string | null;
  end: string | null;
  rows: TaxReportRow[];
  total_collected: string;
  total_paid: string;
  total_net_payable: string;
}

/** How a draft line's tax was settled. `NOT_DETERMINED` lines belong to a
 * workspace with no determining registration and show their code as before. */
export type DocumentTaxSource =
  | "DETERMINED"
  | "OVERRIDE"
  | "MANUAL"
  | "ORIGINAL"
  | "NOT_TAXABLE"
  | "UNRESOLVED"
  | "NOT_DETERMINED";

/** A tax code a person can choose for a line, with its components so the
 * screen can put the rates in words. */
export interface DocumentTaxCodeOption {
  code: string;
  name?: string;
  jurisdiction?: string;
  components?: { name: string; rate: string }[];
}

/** The place of supply determination used for a line and where it came from
 * (`override`, `shipping_address`, `billing_address`, `registered_address`,
 * `gstin`, `home_state`, `unknown`). */
export interface DocumentPlaceOfSupply {
  country: string | null;
  region: string | null;
  source: string;
}

/** What was settled for one draft line, read from `commercial/preview_totals`. */
export interface DraftLineTax {
  /** Null for a line saved before determination existed. */
  tax_source: DocumentTaxSource | null;
  /** The code determination chose, kept when a person picked another. */
  determined_tax_code: string | null;
  tax_reason: string | null;
  /** `determined`, `not_taxable`, `unresolved`, `original` or `attested`. */
  outcome: string | null;
  /** Why the line is not taxable or unresolved (`no_candidate`,
   * `missing_fact:item_category`, `supplier_not_charging_gst`, ...). */
  outcome_reason: string | null;
  place_of_supply: DocumentPlaceOfSupply | null;
  supply: string | null;
  jurisdiction: string | null;
  /** Facts determination did not know (`item_category`, `place_of_supply`, ...). */
  unknown: string[];
  /** The determined code, or the codes an unresolved line could take. */
  candidates: DocumentTaxCodeOption[];
  /** Other active codes a person may choose. */
  other_codes: DocumentTaxCodeOption[];
  /** Determining again now, for the draft's tax date, would give another outcome. */
  stale: boolean;
}

/** The draft's own tax state. */
export interface DraftTaxHeader extends Partial<IndiaDraftTaxHeader> {
  /** The workspace has a determining registration. */
  engaged: boolean;
  /** The date determination runs for, `YYYY-MM-DD`. */
  tax_date: string;
  tax_date_source: "draft" | "today";
  place_of_supply_override: {
    value: string;
    reason: string;
    set_by: string;
  } | null;
  /** Which of the workspace's GSTINs it belongs to; only when it has several. */
  registration?: DocumentGstRegistration | null;
}

/** One calculated draft line with its tax settlement. Money is exact text. */
export interface DraftTaxPreviewLine extends DraftLineTax {
  line_key: string;
  extended: string;
  line_discount: string;
  doc_discount_share: string;
  tax_base: string;
  net: string;
  /** Tax the supplier charges. `0.0000` on a reverse-charge line. */
  tax: string;
  gross: string;
  /** `REVERSE_CHARGE`: the components are tax the business assesses on itself
   * (`self_assessed`), owed to the tax authority and in neither `tax` nor
   * `gross`. Absent from a server that predates reverse charge. */
  charge_basis?: "SUPPLIER" | "REVERSE_CHARGE";
  self_assessed?: string;
  /** Whether this purchase line's tax can be claimed. `null` or absent when
   * nothing decides it: a sale, or a registration without credit rules. */
  input_credit?: LineInputCredit | null;
  tax_code: string | null;
  components: {
    name: string;
    rate: string;
    account_number: string;
    tax_amount: string;
  }[];
}

/** `commercial/preview_totals`: the calculator's figures for a draft and what
 * was settled for each line's tax. */
export interface DraftTaxPreview {
  header_id: string;
  tax: DraftTaxHeader;
  lines: DraftTaxPreviewLine[];
  extended_total: string;
  discount_total: string;
  net_total: string;
  tax_total: string;
  gross_total: string;
  /** Reverse-charge tax across the lines: outside `tax_total` and
   * `gross_total`. */
  self_assessed_total?: string;
  residual_net: string;
}

function query(params: Record<string, string | number | undefined>): string {
  const search = new URLSearchParams();
  for (const [key, value] of Object.entries(params)) {
    if (value !== undefined) search.set(key, String(value));
  }
  const encoded = search.toString();
  return encoded ? `?${encoded}` : "";
}

async function read<T>(path: string, options: CallOptions): Promise<T> {
  return unwrapV2Read<T>(await requestJson<JsonValue>(path, {}, options));
}

/** Canonical entity-scoped setup and exact draft preview. These methods never
 * post a journal, activate a tax registration, or submit a tax return. */
export const taxV2Api = {
  catalog: (params: TaxCatalogQuery, options: CallOptions = {}) =>
    read<TaxCatalog>(
      `/api/v2/finance/reads/tax/catalog${query({ ...params })}`,
      options,
    ),

  profile: async (options: CallOptions = {}): Promise<TaxProfile | null> =>
    (
      await read<{ profile: TaxProfile | null }>(
        "/api/v2/finance/reads/tax/profile",
        options,
      )
    ).profile,

  profileRevision: async (
    version: number,
    options: CallOptions = {},
  ): Promise<TaxProfile | null> =>
    (
      await read<{ profile: TaxProfile | null }>(
        `/api/v2/finance/reads/tax/profile${query({ version })}`,
        options,
      )
    ).profile,

  saveProfile: (
    input: SaveTaxProfileInput,
    idempotencyKey: string,
    options: CallOptions = {},
  ) =>
    financeV2Api.commandWithRecovery(
      "tax.profile.save",
      input as unknown as JsonRecord,
      idempotencyKey,
      options,
    ),

  preview: (params: TaxPreviewQuery, options: CallOptions = {}) =>
    read<TaxPreviewResult>(
      `/api/v2/finance/reads/tax/preview${query({ ...params })}`,
      options,
    ),

  packs: (options: CallOptions = {}) =>
    read<{ packs: TaxPack[]; can_configure: boolean }>(
      "/api/v2/finance/reads/tax/packs",
      options,
    ),

  registrations: (
    params: { include_inactive?: boolean } = {},
    options: CallOptions = {},
  ) =>
    read<{ registrations: TaxRegistration[]; can_configure: boolean }>(
      `/api/v2/finance/reads/tax/registrations${query({
        include_inactive: params.include_inactive ? "true" : undefined,
      })}`,
      options,
    ),

  /** Tax collected and paid per tax code over a date range, net of credit
   * notes, debit notes and voids; optionally for one registration or one
   * jurisdiction. Read-only. */
  taxReport: (params: TaxReportQuery, options: CallOptions = {}) =>
    read<TaxReport>(
      `/api/v2/finance/reads/tax/report${query({ ...params })}`,
      options,
    ),

  /** A draft document's calculated lines with, for each, how its tax was
   * settled, the candidates and other codes a person may choose, and whether
   * determining again now would change it. Read-only. */
  draftTaxPreview: (headerId: string, options: CallOptions = {}) =>
    read<DraftTaxPreview>(
      `/api/v2/finance/reads/commercial/preview_totals${query({
        header_id: headerId,
      })}`,
      options,
    ),

  enableRegistration: (
    input: EnableTaxRegistrationInput,
    idempotencyKey: string,
    options: CallOptions = {},
  ) =>
    financeV2Api.commandWithRecovery(
      "tax.registration.enable",
      input as unknown as JsonRecord,
      idempotencyKey,
      options,
    ),

  disableRegistration: (
    registrationId: string,
    idempotencyKey: string,
    options: CallOptions = {},
  ) =>
    financeV2Api.commandWithRecovery(
      "tax.registration.disable",
      { registration_id: registrationId },
      idempotencyKey,
      options,
    ),

  upgradeRegistration: (
    registrationId: string,
    idempotencyKey: string,
    options: CallOptions = {},
  ) =>
    financeV2Api.commandWithRecovery(
      "tax.registration.upgrade",
      { registration_id: registrationId },
      idempotencyKey,
      options,
    ),
};
