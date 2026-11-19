//! CSV for the party import (roadmap Phase 4, spec party-item-data 4.1 and
//! 4.5): an RFC 4180 reader, the header-to-field mapping, and the template a
//! person can start from. Pure: no React, no network. Money and dates stay
//! text; this module never converts a cell to a number.

/** Split CSV text into records. Handles a BOM, CRLF or LF, quoted fields with
 * commas, newlines and doubled quotes. Blank lines are skipped. */
export function parseCsv(input: string): string[][] {
  const text = input.charCodeAt(0) === 0xfeff ? input.slice(1) : input;
  const rows: string[][] = [];
  let row: string[] = [];
  let field = "";
  let quoted = false;
  let started = false;
  const endField = () => {
    row.push(field);
    field = "";
  };
  const endRow = () => {
    endField();
    if (row.some((cell) => cell.trim() !== "")) rows.push(row);
    row = [];
    started = false;
  };
  for (let i = 0; i < text.length; i++) {
    const ch = text[i] as string;
    if (quoted) {
      if (ch === '"') {
        if (text[i + 1] === '"') {
          field += '"';
          i++;
        } else {
          quoted = false;
        }
      } else {
        field += ch;
      }
      continue;
    }
    if (ch === '"' && field === "") {
      quoted = true;
      started = true;
    } else if (ch === ",") {
      endField();
      started = true;
    } else if (ch === "\r") {
      if (text[i + 1] === "\n") i++;
      endRow();
    } else if (ch === "\n") {
      endRow();
    } else {
      field += ch;
      started = true;
    }
  }
  if (started || field !== "" || row.length > 0) endRow();
  return rows;
}

/** One row as the preview and import commands take it. Empty cells are
 * omitted, so a blank never overwrites a stored value. */
export interface ImportRow {
  /** 1-based line in the file, header included, so messages match the sheet. */
  row: number;
  name: string;
  roles: string[];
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
  payment_terms?: string;
  credit_limit?: string;
  default_currency?: string;
  tax_treatment?: string;
  notes?: string;
}

const FIELDS = [
  "name",
  "role",
  "email",
  "phone",
  "tax_country",
  "tax_type",
  "tax_number",
  "address_line1",
  "address_city",
  "address_region",
  "address_postal_code",
  "address_country",
  "payment_terms",
  "credit_limit",
  "default_currency",
  "tax_treatment",
  "notes",
] as const;
type Field = (typeof FIELDS)[number];

/** Header spellings people use, folded to the field names above. */
const ALIASES: Record<string, Field> = {
  name: "name",
  "party name": "name",
  "company name": "name",
  "display name": "name",
  role: "role",
  type: "role",
  email: "email",
  "e-mail": "email",
  "email address": "email",
  phone: "phone",
  mobile: "phone",
  telephone: "phone",
  "tax country": "tax_country",
  "tax type": "tax_type",
  "tax number": "tax_number",
  "tax id": "tax_number",
  gstin: "tax_number",
  "address line 1": "address_line1",
  address: "address_line1",
  street: "address_line1",
  city: "address_city",
  state: "address_region",
  region: "address_region",
  "postal code": "address_postal_code",
  pincode: "address_postal_code",
  zip: "address_postal_code",
  country: "address_country",
  "payment terms": "payment_terms",
  terms: "payment_terms",
  "credit limit": "credit_limit",
  currency: "default_currency",
  "default currency": "default_currency",
  "tax treatment": "tax_treatment",
  notes: "notes",
};

function fold(header: string): string {
  return header
    .trim()
    .toLowerCase()
    .replace(/[_\s]+/g, " ");
}

function field(header: string): Field | null {
  const folded = fold(header);
  if (ALIASES[folded]) return ALIASES[folded] as Field;
  const underscored = folded.replace(/ /g, "_");
  return (FIELDS as readonly string[]).includes(underscored) ? (underscored as Field) : null;
}

export interface ParsedImport {
  rows: ImportRow[];
  /** Headers that matched no field. They are ignored, and shown to the person. */
  ignoredColumns: string[];
  /** Why nothing can be imported at all (no name column, no data). */
  fatal: string | null;
}

export const MAX_IMPORT_ROWS = 500;

/** Map CSV records to import rows. `defaultRole` applies when a row has no role. */
export function toImportRows(
  records: readonly string[][],
  defaultRole: "CUSTOMER" | "VENDOR",
): ParsedImport {
  const [header, ...data] = records;
  if (!header) return { rows: [], ignoredColumns: [], fatal: "The file is empty." };
  const columns = header.map(field);
  if (!columns.includes("name")) {
    return {
      rows: [],
      ignoredColumns: [],
      fatal: 'The file needs a "name" column. Download the template to see the columns.',
    };
  }
  if (data.length === 0) {
    return { rows: [], ignoredColumns: [], fatal: "The file has a header but no rows." };
  }
  if (data.length > MAX_IMPORT_ROWS) {
    return {
      rows: [],
      ignoredColumns: [],
      fatal: `Import up to ${MAX_IMPORT_ROWS} rows at a time. This file has ${data.length}.`,
    };
  }
  const ignoredColumns = header.filter((_, i) => columns[i] === null && header[i]?.trim());
  const rows = data.map((cells, index): ImportRow => {
    const row: ImportRow = { row: index + 2, name: "", roles: [defaultRole] };
    cells.forEach((raw, i) => {
      const f = columns[i];
      const value = raw.trim();
      if (!f || value === "") return;
      if (f === "name") row.name = value;
      else if (f === "role") {
        const roles = value
          .split(/[|;/]/)
          .map((r) => r.trim().toUpperCase())
          .filter(Boolean);
        if (roles.length > 0) row.roles = roles;
      } else if (f === "tax_country" || f === "address_country" || f === "default_currency") {
        row[f] = value.toUpperCase();
      } else if (f === "tax_type" || f === "tax_treatment") {
        row[f] = value.toUpperCase().replace(/[ -]+/g, "_");
      } else {
        row[f] = value;
      }
    });
    return row;
  });
  return { rows, ignoredColumns, fatal: null };
}

/** A starting file: the header and one example row. */
export function templateCsv(): string {
  const header = FIELDS.join(",");
  const example = [
    "Acme Traders Pvt Ltd",
    "CUSTOMER",
    "accounts@acme.example",
    "+91 20 5550100",
    "IN",
    "GSTIN",
    "27AAPFU0939F1ZV",
    "1 Market Road",
    "Pune",
    "Maharashtra",
    "411001",
    "IN",
    "NET30",
    "250000",
    "INR",
    "REGISTERED",
    "Prefers email",
  ].join(",");
  return `${header}\n${example}\n`;
}
