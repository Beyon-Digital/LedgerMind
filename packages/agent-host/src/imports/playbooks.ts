// Import playbooks: contact exports from Tally, QuickBooks, Xero and Zoho Books
// mapped to the rows of the existing party import (`preview_party_import` and
// `commercial.party.import_rows`). Mapping writes nothing; a person commits.

import { parseCsv } from "./csv.ts";

export type ImportSource = "tally" | "quickbooks" | "xero" | "zoho";
export type Role = "CUSTOMER" | "VENDOR";
export const SOURCES: readonly ImportSource[] = ["tally", "quickbooks", "xero", "zoho"];
export const MAX_IMPORT_ROWS = 500;

export interface ImportRow {
  row: number;
  name: string;
  roles: Role[];
  email?: string;
  phone?: string;
  tax_country?: string;
  tax_type?: string;
  tax_number?: string;
  address_line1?: string;
  address_city?: string;
  address_region?: string;
  address_postal_code?: string;
  address_country?: string;
  default_currency?: string;
  notes?: string;
}

export interface Mapping {
  rows: ImportRow[];
  /** Columns or tags found but not carried over, shown to the person. */
  ignored: string[];
  /** Records left out, with why. */
  skipped: string[];
}

/** A record before the shared clean-up. */
interface Raw {
  line: number;
  name?: string;
  role?: Role;
  email?: string;
  phone?: string;
  gstin?: string;
  taxNumber?: string;
  street?: string[];
  city?: string;
  region?: string;
  postal?: string;
  country?: string;
  currency?: string;
  notes?: string;
}

const COUNTRIES: Record<string, string> = {
  india: "IN",
  "united states": "US",
  "united states of america": "US",
  usa: "US",
  "united kingdom": "GB",
  uk: "GB",
  "united arab emirates": "AE",
  uae: "AE",
  singapore: "SG",
  australia: "AU",
  "new zealand": "NZ",
  canada: "CA",
  germany: "DE",
  france: "FR",
  netherlands: "NL",
  ireland: "IE",
  japan: "JP",
  china: "CN",
  "hong kong": "HK",
  "saudi arabia": "SA",
  qatar: "QA",
  oman: "OM",
  kuwait: "KW",
  bahrain: "BH",
  nepal: "NP",
  "sri lanka": "LK",
  bangladesh: "BD",
  malaysia: "MY",
  thailand: "TH",
  indonesia: "ID",
  "south africa": "ZA",
  kenya: "KE",
  switzerland: "CH",
  sweden: "SE",
  italy: "IT",
  spain: "ES",
};

const GSTIN = /^\d{2}[A-Z]{5}\d{4}[A-Z][A-Z\d]Z[A-Z\d]$/;
const clean = (value: string | undefined): string | undefined =>
  value?.replace(/\s+/g, " ").trim() || undefined;

export function countryCode(value: string | undefined): string | undefined {
  const text = clean(value);
  if (!text) return undefined;
  if (/^[A-Z]{2}$/.test(text)) return text;
  return COUNTRIES[text.toLowerCase()];
}

function toRow(raw: Raw, defaultRole: Role): ImportRow | string {
  const name = clean(raw.name);
  if (!name) return `Line ${raw.line}: no name.`;
  const row: ImportRow = { row: raw.line, name, roles: [raw.role ?? defaultRole] };
  const notes: string[] = [];
  const email = clean(raw.email?.split(/[;,]/)[0]);
  if (email) row.email = email;
  const phone = clean(raw.phone?.split(/[;,/]/)[0]?.replace(/^[A-Za-z ]+:\s*/, ""));
  if (phone) row.phone = phone;
  const gstin = clean(raw.gstin)?.toUpperCase().replace(/\s/g, "");
  const otherTax = clean(raw.taxNumber);
  const country = countryCode(raw.country);
  if (gstin) {
    row.tax_number = gstin;
    row.tax_type = "GSTIN";
    row.tax_country = "IN";
  } else if (otherTax) {
    const upper = otherTax.toUpperCase().replace(/\s/g, "");
    if (GSTIN.test(upper)) {
      row.tax_number = upper;
      row.tax_type = "GSTIN";
      row.tax_country = "IN";
    } else if (country && country !== "IN") {
      row.tax_number = otherTax;
      row.tax_type = "VAT";
      row.tax_country = country;
    } else notes.push(`Tax number: ${otherTax}`);
  }
  const street = clean(
    (raw.street ?? [])
      .map((s) => s.trim())
      .filter(Boolean)
      .join(", "),
  );
  const rest = [clean(raw.city), clean(raw.region), clean(raw.postal)];
  // The import needs a street line, and treats a missing country as India: keep
  // the words as a note rather than file a foreign address as an Indian one.
  const countryUnknown = clean(raw.country) !== undefined && country === undefined;
  if (street && street.length <= 255 && !countryUnknown) {
    row.address_line1 = street;
    if (rest[0]) row.address_city = rest[0];
    if (rest[1]) row.address_region = rest[1];
    if (rest[2]) row.address_postal_code = rest[2];
    if (country) row.address_country = country;
  } else {
    const parts = [street, ...rest, clean(raw.country)].filter(Boolean);
    if (parts.length) notes.push(`Address: ${parts.join(", ")}`);
  }
  const currency = clean(raw.currency)?.toUpperCase();
  if (currency && /^[A-Z]{3}$/.test(currency)) row.default_currency = currency;
  const note = clean(raw.notes);
  if (note) notes.unshift(note);
  if (notes.length) row.notes = notes.join(". ").slice(0, 1000);
  return row;
}

// ── CSV sources ─────────────────────────────────────────────────────────────

type Field = Exclude<keyof Raw, "line" | "role" | "street"> | "street1" | "street2" | "street3";

const fold = (header: string) =>
  header
    .replace(/^\*/, "")
    .trim()
    .toLowerCase()
    .replace(/[_\s]+/g, " ");

/** Column spellings per source, best first. */
const COLUMNS: Record<ImportSource, Partial<Record<Field, string[]>>> = {
  // A ledger list saved from Tally as CSV or Excel-to-CSV; XML is read directly.
  tally: {
    name: ["name", "ledger name", "name of ledger", "particulars"],
    email: ["email", "e-mail", "email id"],
    phone: ["phone no.", "phone no", "phone", "mobile no.", "mobile no", "mobile"],
    gstin: ["gstin/uin", "gstin"],
    street1: ["address"],
    region: ["state", "state name"],
    postal: ["pincode", "pin code"],
    country: ["country"],
  },
  quickbooks: {
    name: [
      "customer",
      "vendor",
      "supplier",
      "customer full name",
      "vendor full name",
      "display name",
      "name",
      "company name",
    ],
    email: ["email", "main email"],
    phone: ["phone numbers", "phone", "main phone"],
    street1: ["billing street", "bill address", "billing address", "address", "street"],
    city: ["billing city", "city"],
    region: ["billing state", "state", "province"],
    postal: ["billing zip", "zip", "postal code"],
    country: ["billing country", "country"],
    taxNumber: ["tax id", "tax registration number", "resale num"],
    currency: ["currency"],
  },
  xero: {
    name: ["contactname", "contact name", "name"],
    email: ["emailaddress", "email address", "email"],
    phone: ["phonenumber", "phone number", "phone", "mobilenumber"],
    street1: ["poaddressline1", "saaddressline1"],
    street2: ["poaddressline2"],
    street3: ["poaddressline3"],
    city: ["pocity", "sacity"],
    region: ["poregion", "saregion"],
    postal: ["popostalcode", "sapostalcode"],
    country: ["pocountry", "sacountry"],
    taxNumber: ["taxnumber", "tax number"],
    currency: ["defaultcurrency", "default currency"],
  },
  zoho: {
    name: ["display name", "contact name", "vendor name", "company name", "customer name"],
    email: ["emailid", "email id", "email"],
    phone: ["phone", "mobilephone", "mobile phone"],
    gstin: ["gst identification number (gstin)", "gstin", "gst no"],
    street1: ["billing address", "billing street"],
    street2: ["billing street2", "billing street 2"],
    city: ["billing city"],
    region: ["billing state"],
    postal: ["billing code", "billing zip"],
    country: ["billing country"],
    currency: ["currency code", "currency"],
    notes: ["notes"],
  },
};

function mapCsv(source: ImportSource, text: string, defaultRole: Role): Mapping {
  const records = parseCsv(text);
  const spec = COLUMNS[source];
  const names = spec.name!;
  // Reports often start with a title block; the header is the first row naming a name column.
  const headerAt = records
    .slice(0, 12)
    .findIndex((cells) => cells.length > 1 && cells.some((cell) => names.includes(fold(cell))));
  if (headerAt < 0)
    throw new Error(
      `This does not look like a ${source} contact export: no name column was found.`,
    );
  const header = records[headerAt]!.map(fold);
  const columns = new Map<Field, number>();
  for (const [field, spellings] of Object.entries(spec) as [Field, string[]][]) {
    const index = spellings.map((s) => header.indexOf(s)).find((i) => i >= 0);
    if (index !== undefined) columns.set(field, index);
  }
  const used = new Set(columns.values());
  const ignored = records[headerAt]!.filter((cell, i) => cell.trim() !== "" && !used.has(i)).map(
    (cell) => cell.trim(),
  );
  const rows: ImportRow[] = [];
  const skipped: string[] = [];
  records.slice(headerAt + 1).forEach((cells, index) => {
    const get = (field: Field) => {
      const i = columns.get(field);
      return i === undefined ? undefined : cells[i];
    };
    // A report's closing line (totals, timestamp) is not a contact.
    if (
      cells.filter((c) => c.trim() !== "").length === 1 &&
      /^(total\b|\w+day,)/i.test(cells.find((c) => c.trim())!.trim())
    )
      return;
    const mapped = toRow(
      {
        line: headerAt + index + 2,
        name: get("name"),
        email: get("email"),
        phone: get("phone"),
        gstin: get("gstin"),
        taxNumber: get("taxNumber"),
        street: [get("street1") ?? "", get("street2") ?? "", get("street3") ?? ""],
        city: get("city"),
        region: get("region"),
        postal: get("postal"),
        country: get("country"),
        currency: get("currency"),
        notes: get("notes"),
      },
      defaultRole,
    );
    if (typeof mapped === "string") skipped.push(mapped);
    else rows.push(mapped);
  });
  return { rows, ignored, skipped };
}

// ── Tally ───────────────────────────────────────────────────────────────────

const ENTITIES: Record<string, string> = { amp: "&", lt: "<", gt: ">", quot: '"', apos: "'" };

function unescapeXml(value: string): string {
  return value.replace(/&(#x[0-9a-fA-F]+|#\d+|\w+);/g, (match, entity: string) => {
    if (entity[0] !== "#") return ENTITIES[entity] ?? match;
    const code = entity[1] === "x" ? parseInt(entity.slice(2), 16) : Number(entity.slice(1));
    // Tally writes control characters as entities; drop them.
    return code >= 32 && code <= 0x10ffff ? String.fromCodePoint(code) : "";
  });
}

function tagValues(block: string, tag: string): string[] {
  const pattern = new RegExp(`<${tag}(?:\\s[^>]*)?>([^<]*)</${tag}>`, "gi");
  return [...block.matchAll(pattern)].map((m) => unescapeXml(m[1]!).trim()).filter(Boolean);
}

/** Ledger masters under Sundry Debtors (customers) and Sundry Creditors
 * (vendors), including groups nested under them. */
function mapTallyXml(text: string): Mapping {
  const groupParent = new Map<string, string>();
  for (const match of text.matchAll(/<GROUP\s+NAME="([^"]*)"[^>]*>([\s\S]*?)<\/GROUP>/gi)) {
    const parent = tagValues(match[2]!, "PARENT")[0];
    if (parent) groupParent.set(unescapeXml(match[1]!).toLowerCase(), parent.toLowerCase());
  }
  const roleOf = (group: string): Role | null => {
    let current = group.toLowerCase();
    for (let depth = 0; depth < 12 && current; depth++) {
      if (current === "sundry debtors") return "CUSTOMER";
      if (current === "sundry creditors") return "VENDOR";
      current = groupParent.get(current) ?? "";
    }
    return null;
  };
  const rows: ImportRow[] = [];
  let others = 0;
  let record = 0;
  const skipped: string[] = [];
  for (const match of text.matchAll(/<LEDGER\s+NAME="([^"]*)"[^>]*>([\s\S]*?)<\/LEDGER>/gi)) {
    record++;
    const block = match[2]!;
    const role = roleOf(tagValues(block, "PARENT")[0] ?? "");
    if (!role) {
      others++;
      continue;
    }
    const first = (...tags: string[]) => tags.map((tag) => tagValues(block, tag)[0]).find(Boolean);
    const mapped = toRow(
      {
        line: record,
        role,
        name: unescapeXml(match[1]!),
        email: first("EMAIL"),
        phone: first("LEDGERPHONE", "LEDGERMOBILE"),
        gstin: first("PARTYGSTIN", "GSTIN", "GSTREGISTRATIONNUMBER"),
        street: tagValues(block, "ADDRESS"),
        region: first("LEDSTATENAME", "STATENAME", "PRIORSTATENAME"),
        postal: first("PINCODE"),
        country: first("COUNTRYNAME", "COUNTRYOFRESIDENCE"),
        currency: first("CURRENCYNAME"),
      },
      role,
    );
    if (typeof mapped === "string") skipped.push(mapped);
    else rows.push(mapped);
  }
  if (record === 0)
    throw new Error("No ledgers were found. In Tally, export Masters as XML and pick that file.");
  const ignored = others > 0 ? [`${others} ledgers outside Sundry Debtors and Creditors`] : [];
  return { rows, ignored, skipped };
}

export function mapExport(source: ImportSource, text: string, defaultRole: Role): Mapping {
  const mapping =
    source === "tally" && text.trimStart().startsWith("<")
      ? mapTallyXml(text)
      : mapCsv(source, text, defaultRole);
  if (mapping.rows.length === 0) throw new Error("No contacts were found in this file.");
  if (mapping.rows.length > MAX_IMPORT_ROWS) {
    throw new Error(
      `Import up to ${MAX_IMPORT_ROWS} contacts at a time. This file has ${mapping.rows.length}.`,
    );
  }
  return mapping;
}
