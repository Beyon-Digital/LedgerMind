//! Pure helpers for the full party record (roadmap Phase 4, spec
//! party-item-data): labels, grouping, address formatting and form checks.
//! No React and no network, so every rule here has a plain unit test.

import type {
  DuplicateReason,
  AddressChange,
  AddressKind,
  ChannelKind,
  PartyAddress,
  PartyChannel,
  PartyRole,
  TaxTreatment,
} from "../suite/api";

export const ADDRESS_KINDS: ReadonlyArray<{ value: AddressKind; label: string }> = [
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

export const CHANNEL_LABEL: Record<ChannelKind, string> = {
  EMAIL: "Email",
  PHONE: "Phone",
  OTHER: "Other",
};

/** Tax identity types a person can pick. Checksums per type arrive with
 * requirement 2.2; the list is the vocabulary, not a validation. */
export const TAX_IDENTITY_TYPES: ReadonlyArray<{ value: string; label: string }> = [
  { value: "GSTIN", label: "GSTIN" },
  { value: "PAN", label: "PAN" },
  { value: "TAN", label: "TAN" },
  { value: "VAT", label: "VAT number" },
  { value: "EIN", label: "EIN" },
  { value: "TIN", label: "TIN" },
  { value: "OTHER", label: "Other" },
];

/** Countries offered for addresses and tax identities. India first because it
 * is the launch jurisdiction; the rest are the packs the tax engine ships. */
export const COUNTRIES: ReadonlyArray<{ value: string; label: string }> = [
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

export function countryLabel(code: string): string {
  return COUNTRIES.find((c) => c.value === code)?.label ?? code;
}

export function addressKindLabel(kind: AddressKind): string {
  return ADDRESS_KINDS.find((k) => k.value === kind)?.label ?? kind;
}

export interface AddressGroup {
  kind: AddressKind;
  label: string;
  items: PartyAddress[];
}

/** Addresses grouped by kind in the order of {@link ADDRESS_KINDS}; within a
 * kind the primary address comes first. Kinds with no address are omitted. */
export function groupAddresses(addresses: readonly PartyAddress[]): AddressGroup[] {
  return ADDRESS_KINDS.flatMap(({ value, label }) => {
    const items = addresses
      .filter((a) => a.address_kind === value)
      .sort((a, b) => Number(b.is_primary) - Number(a.is_primary));
    return items.length > 0 ? [{ kind: value, label, items }] : [];
  });
}

/** The lines of one address as shown on the record: street, then locality. */
export function addressLines(a: PartyAddress): string[] {
  const locality = [a.city, a.region, a.postal_code].filter((x): x is string => Boolean(x));
  return [a.line1, a.line2 ?? "", locality.join(", "), countryLabel(a.country_code)].filter(
    (line) => line.trim() !== "",
  );
}

/** The primary channel of a kind, else the first one. */
export function mainChannel(
  channels: readonly PartyChannel[],
  kind: ChannelKind,
): PartyChannel | undefined {
  const of = channels.filter((c) => c.channel === kind);
  return of.find((c) => c.is_primary) ?? of[0];
}

export interface AddressForm {
  kind: AddressKind;
  line1: string;
  line2: string;
  city: string;
  region: string;
  postalCode: string;
  country: string;
  primary: boolean;
}

export function emptyAddressForm(country = "IN"): AddressForm {
  return {
    kind: "BILLING",
    line1: "",
    line2: "",
    city: "",
    region: "",
    postalCode: "",
    country,
    primary: false,
  };
}

export function addressToForm(a: PartyAddress): AddressForm {
  return {
    kind: a.address_kind,
    line1: a.line1,
    line2: a.line2 ?? "",
    city: a.city ?? "",
    region: a.region ?? "",
    postalCode: a.postal_code ?? "",
    country: a.country_code,
    primary: a.is_primary,
  };
}

/** Field errors for the address form; an empty object means it can be saved. */
export function addressErrors(form: AddressForm): Partial<Record<keyof AddressForm, string>> {
  const errors: Partial<Record<keyof AddressForm, string>> = {};
  if (!form.line1.trim()) errors.line1 = "Enter the street address.";
  else if (form.line1.trim().length > 255) errors.line1 = "Use up to 255 characters.";
  if (form.line2.trim().length > 255) errors.line2 = "Use up to 255 characters.";
  if (form.city.trim().length > 127) errors.city = "Use up to 127 characters.";
  if (form.region.trim().length > 127) errors.region = "Use up to 127 characters.";
  if (form.postalCode.trim().length > 31) errors.postalCode = "Use up to 31 characters.";
  if (!/^[A-Z]{2}$/.test(form.country)) errors.country = "Choose a country.";
  return errors;
}

/** The wire change for an address form. `key` names a NEW address within one
 * attempt; an existing address is addressed by id and keeps it. */
export function addressChange(
  form: AddressForm,
  key: string,
  existing?: Pick<PartyAddress, "address_id">,
): AddressChange {
  const clean = (v: string) => (v.trim() === "" ? null : v.trim());
  return {
    ...(existing ? { address_id: existing.address_id } : {}),
    address_key: key,
    address_kind: form.kind,
    line1: form.line1.trim(),
    line2: clean(form.line2),
    city: clean(form.city),
    region: clean(form.region),
    postal_code: clean(form.postalCode),
    country_code: form.country,
    is_primary: form.primary,
  };
}

/** Light email shape check; the server stores what it is given. */
export function emailError(value: string): string | null {
  const v = value.trim();
  if (!v) return "Enter an email address.";
  if (v.length > 255) return "Use up to 255 characters.";
  return /^[^\s@]+@[^\s@]+\.[^\s@]+$/.test(v) ? null : "Enter a valid email address.";
}

export function phoneError(value: string): string | null {
  const v = value.trim();
  if (!v) return "Enter a phone number.";
  if (v.length > 255) return "Use up to 255 characters.";
  return /^[+()\-.\d\s]{5,}$/.test(v) ? null : "Use digits, spaces and + ( ) - only.";
}

/** Terms code: letters, digits, dash and underscore, at most 31 characters. */
export function termsCodeError(value: string): string | null {
  const v = value.trim();
  if (!v) return "Enter a short code, for example NET30.";
  return /^[A-Za-z0-9_-]{1,31}$/.test(v)
    ? null
    : "Use letters, digits, dash or underscore, up to 31 characters.";
}

export function termsLabel(t: { code: string; label: string; due_days: number }): string {
  return t.due_days === 0 ? `${t.label} (due on receipt)` : `${t.label} (${t.due_days} days)`;
}

/** Roles to open and close to move from `current` to `wanted`. */
export function roleDiff(
  current: readonly PartyRole[],
  wanted: readonly PartyRole[],
): { open: PartyRole[]; close: PartyRole[] } {
  return {
    open: wanted.filter((r) => !current.includes(r)),
    close: current.filter((r) => !wanted.includes(r)),
  };
}

export const TAX_TREATMENTS: ReadonlyArray<{ value: TaxTreatment; label: string; help: string }> = [
  { value: "REGISTERED", label: "Registered", help: "Has a GSTIN or equivalent and charges tax." },
  { value: "UNREGISTERED", label: "Unregistered", help: "Not registered for GST or VAT." },
  {
    value: "COMPOSITION",
    label: "Composition scheme",
    help: "Pays tax at a flat rate and cannot pass on credit.",
  },
  { value: "SEZ", label: "Special economic zone", help: "Supplies to or from an SEZ unit." },
  { value: "OVERSEAS", label: "Overseas", help: "Based outside the country." },
];

export function taxTreatmentLabel(value: TaxTreatment | null | undefined): string {
  return TAX_TREATMENTS.find((t) => t.value === value)?.label ?? "Not set";
}

/** Currencies offered for a party default; the workspace's own comes first. */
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

/** Empty is allowed (no limit). Otherwise a non-negative amount with at most
 * four decimals, checked as text: a credit limit never passes through a float. */
export function creditLimitError(text: string): string | null {
  const t = text.trim();
  if (!t) return null;
  if (!/^\d{1,24}(\.\d{1,4})?$/.test(t)) {
    return "Enter an amount such as 250000 or 250000.50, with at most four decimals.";
  }
  return null;
}

function group(int: string, indian: boolean): string {
  if (int.length <= 3) return int;
  const head = int.slice(0, -3);
  const tail = int.slice(-3);
  const size = indian ? 2 : 3;
  const parts: string[] = [];
  for (let i = head.length; i > 0; i -= size) parts.unshift(head.slice(Math.max(0, i - size), i));
  return `${parts.join(",")},${tail}`;
}

/** "125000.5000" in INR becomes "INR 1,25,000.50". Exact string handling: the
 * digits are only regrouped, never converted to a number. Keeps four decimals
 * only when the last two are not zero. */
export function formatCreditLimit(text: string, currency: string | null): string {
  const [int = "0", frac = ""] = text.split(".");
  const cents = frac.padEnd(4, "0");
  const shown = cents.slice(2) === "00" ? cents.slice(0, 2) : cents;
  const amount = `${group(int, currency === "INR")}.${shown}`;
  return currency ? `${currency} ${amount}` : amount;
}

/** A sentence for the reasons the server gives when a tax number is refused. */
export function identityReasonText(message: string): string | null {
  const table: ReadonlyArray<[string, string]> = [
    [
      "gstin_invalid",
      "That is not a valid GSTIN. Check all 15 characters, including the last one.",
    ],
    ["gstin_requires_india", "A GSTIN belongs to India. Choose India as the country."],
    ["pan_invalid", "That is not a valid PAN. It has 5 letters, 4 digits and 1 letter."],
    ["tan_invalid", "That is not a valid TAN. It has 4 letters, 5 digits and 1 letter."],
    ["cin_invalid", "That is not a valid CIN. It has 21 characters."],
    [
      "identity_type_requires_india",
      "PAN, TAN and CIN belong to India. Choose India as the country.",
    ],
    [
      "identity_value_invalid",
      "Use letters, digits, dots, dashes and slashes only, up to 63 characters.",
    ],
    ["identity_value_empty", "Enter the number."],
    ["invalid_credit_limit", "The credit limit must be 0 or more, with at most four decimals."],
    ["invalid_default_currency", "Choose a three-letter currency code."],
  ];
  const hit = table.find(([key]) => message.includes(key));
  return hit ? hit[1] : null;
}

const REASON_TEXT: Record<DuplicateReason, string> = {
  tax_id: "same tax number",
  name: "similar name",
  email: "same email",
};

/** "same tax number, similar name" for a duplicate's reasons, strongest first. */
export function duplicateReasons(reasons: readonly DuplicateReason[]): string {
  const order: DuplicateReason[] = ["tax_id", "email", "name"];
  return order
    .filter((r) => reasons.includes(r))
    .map((r) => REASON_TEXT[r])
    .join(", ");
}

/** A sentence for the refusals this lane raises beyond tax numbers. */
export function mergeReasonText(message: string): string | null {
  const table: ReadonlyArray<[string, string]> = [
    [
      "duplicate_party",
      "Another record already has this tax number. Review it, or save anyway if both are right.",
    ],
    ["merge_same_party", "Choose two different records."],
    ["merge_target_inactive", "The record to keep must be active."],
    ["merge_already_merged", "One of these records was already merged into another."],
    [
      "party_merged_cannot_reactivate",
      "A merged record cannot be reactivated. Open the record it was merged into.",
    ],
    ["version_conflict", "Someone changed this record. Reload it and try again."],
  ];
  const hit = table.find(([key]) => message.includes(key));
  return hit ? hit[1] : null;
}
