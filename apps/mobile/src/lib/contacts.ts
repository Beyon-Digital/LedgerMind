//! Reads, commands and words for Contacts: everyone with what they owe and are
//! owed, and one contact's record. Ported from the web's `features/contacts`.

import {
  formatAmount,
  scaledMoney,
  type CallOptions,
  type JsonRecord,
  type PayeeDetailsStored,
} from "@finops/api-client";

import { read, readPage, run } from "./items";

// ---------------------------------------------------------------------------
// everyone, with balances (`commercial/search_parties`)
// ---------------------------------------------------------------------------

export interface PartyBalance {
  currency: string;
  receivable: string;
  payable: string;
}

export interface PartyRow {
  party_id: string;
  display_name: string;
  status: string;
  roles: string[];
  email: string | null;
  balances?: PartyBalance[];
}

export const searchParties = (
  params: { q?: string; cursor?: string },
  options: CallOptions = {},
) =>
  readPage<PartyRow>(
    "commercial/search_parties",
    { ...params, limit: 50 },
    options,
  );

/** What each side owes the other: "Owes you" ₹5.00, "You owe" $3.00, one
 * entry per currency. */
export function balancesOwed(
  rows: readonly PartyBalance[] = [],
): { side: "Owes you" | "You owe"; amount: string }[] {
  const lines = (key: "receivable" | "payable", side: "Owes you" | "You owe") =>
    rows
      .filter((row) => scaledMoney(row[key]) !== 0n)
      .map((row) => ({ side, amount: formatAmount(row[key], row.currency) }));
  return [...lines("receivable", "Owes you"), ...lines("payable", "You owe")];
}

/** The same in words, for one line of text. */
export const balanceWords = (rows?: readonly PartyBalance[]): string[] =>
  balancesOwed(rows).map(({ side, amount }) => `${side} ${amount}`);

// ---------------------------------------------------------------------------
// the record (`commercial/get_party`)
// ---------------------------------------------------------------------------

export type AddressKind =
  | "REGISTERED"
  | "BILLING"
  | "SHIPPING"
  | "REMIT_TO"
  | "OTHER";
export type PartyRole = "CUSTOMER" | "VENDOR" | "PAYEE";
export type TaxTreatment =
  | "REGISTERED"
  | "UNREGISTERED"
  | "COMPOSITION"
  | "SEZ"
  | "OVERSEAS";

export interface PartyAddress {
  address_id: string;
  address_kind: AddressKind;
  line1: string;
  line2: string | null;
  city: string | null;
  region: string | null;
  postal_code: string | null;
  country_code: string;
  is_primary: boolean;
}

export interface PartyChannel {
  channel_id: string;
  channel: "EMAIL" | "PHONE" | "OTHER";
  channel_value: string;
  is_primary: boolean;
}

export interface PartyTaxIdentity {
  tax_identity_id: string;
  jurisdiction: string;
  identity_type: string;
  identity_value: string;
  state_name?: string | null;
  checksum_valid?: boolean;
}

export interface PartyDuplicate {
  party_id: string;
  display_name: string;
  status: "ACTIVE" | "INACTIVE";
  reasons: Array<"tax_id" | "name" | "email">;
  row_version: number;
}

/** Records that look like this one: by name, email or tax number. */
export const findPartyDuplicates = async (
  params: { name?: string; email?: string },
  options: CallOptions = {},
): Promise<PartyDuplicate[]> =>
  (
    await read<{ items?: PartyDuplicate[] }>(
      "commercial/find_party_duplicates",
      params,
      options,
    )
  ).items ?? [];

export interface PaymentTerms {
  payment_terms_id: string;
  code: string;
  label: string;
  due_days: number;
}

export interface PartyRecord {
  party_id: string;
  display_name: string;
  status: "ACTIVE" | "INACTIVE";
  notes: string;
  row_version: number;
  roles: PartyRole[];
  default_payment_terms_id: string | null;
  default_payment_terms: PaymentTerms | null;
  credit_limit: string | null;
  default_currency: string | null;
  tax_treatment: TaxTreatment | null;
  warnings: Array<{
    code: string;
    message: string;
    address_id: string | null;
  }>;
  duplicates: PartyDuplicate[];
  merged_into: { party_id: string; display_name: string } | null;
  merged_from: Array<{ party_id: string; display_name: string }>;
  addresses: PartyAddress[];
  channels: PartyChannel[];
  tax_identities: PartyTaxIdentity[];
}

export const getParty = (partyId: string, options: CallOptions = {}) =>
  read<PartyRecord>("commercial/get_party", { party_id: partyId }, options);

export const listPaymentTerms = async (options: CallOptions = {}) =>
  (
    await read<{ items?: PaymentTerms[] }>(
      "commercial/list_payment_terms",
      {},
      options,
    )
  ).items ?? [];

export interface PartyPatch {
  display_name?: string;
  notes?: string;
  status?: "ACTIVE" | "INACTIVE";
  default_payment_terms_id?: string;
  credit_limit?: string;
  default_currency?: string;
  tax_treatment?: TaxTreatment;
  clear_fields?: Array<
    | "credit_limit"
    | "default_currency"
    | "tax_treatment"
    | "default_payment_terms"
  >;
  remove_address_ids?: string[];
  remove_channel_ids?: string[];
  remove_tax_identities?: Array<{
    jurisdiction: string;
    identity_type: string;
  }>;
  acknowledge_duplicates?: boolean;
  open_roles?: PartyRole[];
  close_roles?: PartyRole[];
  addresses?: Array<Record<string, string | boolean | null>>;
  channels?: Array<Record<string, string | boolean>>;
  tax_identities?: Array<{
    jurisdiction: string;
    identity_type: string;
    identity_value: string;
  }>;
}

/** `commercial.party.update`, gated by the record's `row_version`. */
export const updateParty = (
  party: Pick<PartyRecord, "party_id" | "row_version">,
  patch: PartyPatch,
  key: string,
) =>
  run(
    "commercial.party.update",
    {
      party_id: party.party_id,
      expected_version: party.row_version,
      open_roles: [],
      close_roles: [],
      addresses: [],
      channels: [],
      tax_identities: [],
      ...(patch as JsonRecord),
    },
    key,
  );

/** Keeps `target` and folds `source` into it; documents are not rewritten. */
export const mergeParties = (
  source: Pick<PartyRecord, "party_id" | "row_version">,
  target: Pick<PartyRecord, "party_id" | "row_version">,
  key: string,
) =>
  run(
    "commercial.party.merge",
    {
      source_party_id: source.party_id,
      target_party_id: target.party_id,
      expected_source_version: source.row_version,
      expected_target_version: target.row_version,
    },
    key,
  );

export const createPaymentTerms = async (
  input: { code: string; label: string; due_days: number },
  key: string,
) =>
  String(
    (
      await run(
        "commercial.terms.upsert",
        { ...input, discount_percent: null, discount_days: null },
        key,
      )
    ).payment_terms_id ?? "",
  );

// ---------------------------------------------------------------------------
// documents and bank details
// ---------------------------------------------------------------------------

export interface HeaderRow {
  header_id: string;
  document_kind: string;
  status: string;
  document_number: string | null;
  temporary_ref: string;
  currency: string;
  issue_date: string | null;
  due_date: string | null;
  gross_total: string;
  lines_gross_total: string;
  created_at: string;
}

export const listPartyDocuments = (
  partyId: string,
  cursor: string | undefined,
  options: CallOptions = {},
) =>
  readPage<HeaderRow>(
    "commercial/list_headers",
    { party_id: partyId, limit: 25, cursor },
    options,
  );

export interface Beneficiary extends PayeeDetailsStored {
  beneficiary_id: string;
  label: string;
  currency: string;
  /** Masked: the server never returns the account number. */
  account_display: string;
}

export const listBeneficiaries = async (
  partyId: string,
  options: CallOptions = {},
) =>
  (
    await read<{ items?: Beneficiary[] }>(
      "commercial/list_beneficiaries",
      { party_id: partyId, status: "ACTIVE" },
      options,
    )
  ).items ?? [];

/** The account number is sent once, here, under a random key (never one made
 * from the number), and never comes back. */
export async function storeBankDetail(
  input: {
    account_number: string;
    routing_code?: string;
    account_holder?: string;
  },
  key: string,
): Promise<{ secret_ref: string; account_display: string }> {
  const out = await run("commercial.bank_detail.store", { ...input }, key);
  return {
    secret_ref: String(out.secret_ref ?? ""),
    account_display: String(out.account_display ?? ""),
  };
}

export function registerBeneficiary(
  input: {
    party_id: string;
    label: string;
    currency: string;
    account_display: string;
    secret_ref: string;
  },
  key: string,
) {
  return run("commercial.beneficiary.register", { ...input }, key);
}

/** Spaces and hyphens are formatting, not part of the number. */
export const stripNumber = (value: string): string =>
  value.replace(/[\s-]/g, "");

export function accountNumberError(raw: string): string | null {
  const value = stripNumber(raw);
  if (!value) return "Enter the account number.";
  if (!/^[A-Za-z0-9]+$/.test(value)) return "Use letters and digits only.";
  if (/^\d+$/.test(value)) {
    return value.length >= 5 && value.length <= 20
      ? null
      : "Enter 5 to 20 digits.";
  }
  return /^[A-Za-z]{2}\d{2}[A-Za-z0-9]{11,30}$/.test(value)
    ? null
    : "Enter 5 to 20 digits, or an IBAN that starts with two letters and two digits.";
}

export function routingCodeError(raw: string): string | null {
  const value = stripNumber(raw);
  return !value || /^[A-Za-z0-9]{1,16}$/.test(value)
    ? null
    : "Use up to 16 letters or digits.";
}

// ---------------------------------------------------------------------------
// words and checks
// ---------------------------------------------------------------------------

type Option<T extends string = string> = { value: T; label: string };

export const ADDRESS_KINDS: ReadonlyArray<Option<AddressKind>> = [
  { value: "REGISTERED", label: "Registered" },
  { value: "BILLING", label: "Billing" },
  { value: "SHIPPING", label: "Shipping" },
  { value: "REMIT_TO", label: "Remit to" },
  { value: "OTHER", label: "Other" },
];

export const ROLE_LABEL: Record<PartyRole, string> = {
  CUSTOMER: "Customer",
  VENDOR: "Vendor",
  PAYEE: "Payee",
};

export const ROLES: readonly PartyRole[] = ["CUSTOMER", "VENDOR", "PAYEE"];

export const roleWords = (roles: readonly string[]): string =>
  roles.map((role) => role.charAt(0) + role.slice(1).toLowerCase()).join(", ");

export const TAX_IDENTITY_TYPES: ReadonlyArray<Option> = [
  { value: "GSTIN", label: "GSTIN" },
  { value: "PAN", label: "PAN" },
  { value: "TAN", label: "TAN" },
  { value: "VAT", label: "VAT number" },
  { value: "EIN", label: "EIN" },
  { value: "TIN", label: "TIN" },
  { value: "OTHER", label: "Other" },
];

export const COUNTRIES: ReadonlyArray<Option> = [
  { value: "IN", label: "India" },
  { value: "AE", label: "United Arab Emirates" },
  { value: "AU", label: "Australia" },
  { value: "DE", label: "Germany" },
  { value: "FR", label: "France" },
  { value: "GB", label: "United Kingdom" },
  { value: "NZ", label: "New Zealand" },
  { value: "SA", label: "Saudi Arabia" },
  { value: "SG", label: "Singapore" },
  { value: "US", label: "United States" },
];

export const countryLabel = (code: string): string =>
  COUNTRIES.find((c) => c.value === code)?.label ?? code;

export const TAX_TREATMENTS: ReadonlyArray<Option<TaxTreatment>> = [
  { value: "REGISTERED", label: "Registered" },
  { value: "UNREGISTERED", label: "Unregistered" },
  { value: "COMPOSITION", label: "Composition scheme" },
  { value: "SEZ", label: "Special economic zone" },
  { value: "OVERSEAS", label: "Overseas" },
];

export const taxTreatmentLabel = (value: TaxTreatment | null): string =>
  TAX_TREATMENTS.find((t) => t.value === value)?.label ?? "Not set";

export const CURRENCIES: readonly string[] = [
  "INR",
  "USD",
  "EUR",
  "GBP",
  "AED",
  "AUD",
  "SGD",
  "SAR",
  "NZD",
  "CAD",
  "JPY",
  "CHF",
];

/** The known currencies, with the chosen one kept in the list. */
export const currencyOptions = (chosen?: string | null): Option[] =>
  (chosen && !CURRENCIES.includes(chosen)
    ? [chosen, ...CURRENCIES]
    : CURRENCIES
  ).map((code) => ({ value: code, label: code }));

export const termsLabel = (t: PaymentTerms): string =>
  t.due_days === 0
    ? `${t.label} (due on receipt)`
    : `${t.label} (${t.due_days} days)`;

export function addressLines(a: PartyAddress): string[] {
  const locality = [a.city, a.region, a.postal_code].filter(Boolean);
  return [
    a.line1,
    a.line2 ?? "",
    locality.join(", "),
    countryLabel(a.country_code),
  ].filter((line) => line.trim() !== "");
}

/** By kind, the primary of a kind first. */
export function sortAddresses(
  addresses: readonly PartyAddress[],
): PartyAddress[] {
  const rank = (a: PartyAddress) =>
    ADDRESS_KINDS.findIndex((k) => k.value === a.address_kind);
  return [...addresses].sort(
    (a, b) => rank(a) - rank(b) || Number(b.is_primary) - Number(a.is_primary),
  );
}

export function emailError(value: string): string | null {
  const v = value.trim();
  if (!v) return "Enter an email address.";
  return /^[^\s@]+@[^\s@]+\.[^\s@]+$/.test(v)
    ? null
    : "Enter a valid email address.";
}

export function phoneError(value: string): string | null {
  const v = value.trim();
  if (!v) return "Enter a phone number.";
  return /^[+()\-.\d\s]{5,}$/.test(v)
    ? null
    : "Use digits, spaces and + ( ) - only.";
}

export function creditLimitError(text: string): string | null {
  const t = text.trim();
  return !t || /^\d{1,24}(\.\d{1,4})?$/.test(t)
    ? null
    : "Enter an amount such as 250000 or 250000.50, with at most four decimals.";
}

export function termsCodeError(value: string): string | null {
  const v = value.trim();
  if (!v) return "Enter a short code, for example NET30.";
  return /^[A-Za-z0-9_-]{1,31}$/.test(v)
    ? null
    : "Use letters, digits, dash or underscore, up to 31 characters.";
}

export function roleDiff(
  current: readonly PartyRole[],
  wanted: readonly PartyRole[],
): { open: PartyRole[]; close: PartyRole[] } {
  return {
    open: wanted.filter((r) => !current.includes(r)),
    close: current.filter((r) => !wanted.includes(r)),
  };
}

const REASONS: ReadonlyArray<[string, string]> = [
  [
    "gstin_invalid",
    "That is not a valid GSTIN. Check all 15 characters, including the last one.",
  ],
  [
    "gstin_requires_india",
    "A GSTIN belongs to India. Choose India as the country.",
  ],
  [
    "pan_invalid",
    "That is not a valid PAN. It has 5 letters, 4 digits and 1 letter.",
  ],
  [
    "tan_invalid",
    "That is not a valid TAN. It has 4 letters, 5 digits and 1 letter.",
  ],
  ["cin_invalid", "That is not a valid CIN. It has 21 characters."],
  [
    "identity_type_requires_india",
    "PAN, TAN and CIN belong to India. Choose India as the country.",
  ],
  [
    "identity_value_invalid",
    "Use letters, digits, dots, dashes and slashes only, up to 63 characters.",
  ],
  [
    "invalid_credit_limit",
    "The credit limit must be 0 or more, with at most four decimals.",
  ],
  ["invalid_default_currency", "Choose a three-letter currency code."],
  [
    "duplicate_party",
    "Another record already has this tax number. Review it, or save anyway if both are right.",
  ],
  ["merge_same_party", "Choose two different records."],
  ["merge_target_inactive", "The record to keep must be active."],
  [
    "merge_already_merged",
    "One of these records was already merged into another.",
  ],
  [
    "party_merged_cannot_reactivate",
    "A merged record cannot be reactivated. Open the record it was merged into.",
  ],
  ["version_conflict", "Someone changed this record. Reload it and try again."],
  ["capability:", "You do not have permission to do this."],
];

export function partyRefusal(error: unknown): string {
  const text = error instanceof Error ? error.message : "";
  return (
    REASONS.find(([key]) => text.includes(key))?.[1] ??
    (text || "The change could not be saved. Try again.")
  );
}

const MATCHED: Record<PartyDuplicate["reasons"][number], string> = {
  tax_id: "same tax number",
  email: "same email",
  name: "similar name",
};

export const duplicateReasons = (reasons: PartyDuplicate["reasons"]): string =>
  (["tax_id", "email", "name"] as const)
    .filter((r) => reasons.includes(r))
    .map((r) => MATCHED[r])
    .join(", ");

/** A new customer or vendor. `key` belongs to this entry: two people can share
 * a name. */
export const createContact = (
  spec: {
    kind: string;
    name: string;
    email?: string | null;
    phone?: string | null;
    notes?: string;
  },
  key: string,
) =>
  run(
    "commercial.party.create",
    {
      display_name: spec.name,
      party_kind: "ORGANIZATION",
      notes: spec.notes ?? "",
      roles: [spec.kind],
      addresses: [],
      channels: [
        ["email", "EMAIL", spec.email] as const,
        ["phone", "PHONE", spec.phone] as const,
      ].flatMap(([channel_key, channel, channel_value]) =>
        channel_value
          ? [{ channel_key, channel, channel_value, is_primary: true }]
          : [],
      ),
      tax_identities: [],
    },
    key,
  );
