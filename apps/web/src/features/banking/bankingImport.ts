//! Statement import: file setup, CSV column mapping, staging, and the review
//! read. Wire surface: `banking.import.{stage,parse,commit}` commands and the
//! `banking/list_staged_rows` read. Money stays a string end to end.
//!
//! Size rules (server-side): the stage command accepts the file bytes inline
//! only up to 8 KiB. A larger file (up to 4 MiB) goes through the evidence path:
//! upload to the vault, `evidence.register`, then stage by `evidence_id`.

import {
  ApiError,
  commandIdempotencyKey,
  financeV2Api,
  requestJson,
  unwrapV2Read,
  type CallOptions,
  type JsonRecord,
} from "@finops/api-client";

import { activeTenantId } from "../../lib/active-workspace";
import { accountingApi } from "../../lib/accounting-api";
import { registerEvidence } from "../money-out/api";
import { failureMessage, resultOf, succeeded, type Page } from "../suite/api";
import { fileRefusal, rowProblem } from "./statementWords";

// ---------------------------------------------------------------------------
// limits
// ---------------------------------------------------------------------------

/** Largest file the stage command takes inline (`MAX_INLINE_CONTENT_BYTES`). */
export const INLINE_LIMIT_BYTES = 8 * 1024;
/** Largest statement file the server stages (`MAX_CONTENT_BYTES`). */
export const MAX_FILE_BYTES = 4 * 1024 * 1024;
/** How many staged rows the review loads before it stops paging. */
const REVIEW_PAGE_SIZE = 100;
const REVIEW_MAX_PAGES = 20;

export type StagePath = "inline" | "evidence" | "too_large";

/** Which way a file of this size reaches the server. */
export function stagePath(sizeBytes: number): StagePath {
  if (sizeBytes > MAX_FILE_BYTES) return "too_large";
  return sizeBytes <= INLINE_LIMIT_BYTES ? "inline" : "evidence";
}

// ---------------------------------------------------------------------------
// reading the chosen file in the browser
// ---------------------------------------------------------------------------

function readWith<T extends string | ArrayBuffer>(read: (reader: FileReader) => void): Promise<T> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(reader.result as T);
    reader.onerror = () => reject(new Error("That file could not be read."));
    read(reader);
  });
}

/** Text of the start of a file; enough to see the header line. */
export function readHead(file: Blob, bytes = 64 * 1024): Promise<string> {
  return readWith<string>((r) => r.readAsText(file.slice(0, bytes)));
}

export function readBuffer(file: Blob): Promise<ArrayBuffer> {
  return readWith<ArrayBuffer>((r) => r.readAsArrayBuffer(file));
}

// ---------------------------------------------------------------------------
// file format and CSV setup
// ---------------------------------------------------------------------------

export type ImportFormat = "CSV" | "OFX" | "QFX" | "MT940" | "CAMT053";

export const FORMAT_OPTIONS: readonly { value: ImportFormat; label: string }[] = [
  { value: "CSV", label: "CSV file" },
  { value: "OFX", label: "OFX file" },
  { value: "QFX", label: "QFX file" },
  { value: "MT940", label: "MT940 file" },
  { value: "CAMT053", label: "CAMT.053 file" },
];

/** The parser each format declares. The server reads no other for it. */
function parserOf(format: ImportFormat, ofxVersion: 1 | 2): { name: string; version: number } {
  switch (format) {
    case "CSV":
      return { name: "csv", version: 1 };
    case "MT940":
      return { name: "mt940", version: 1 };
    case "CAMT053":
      return { name: "camt053", version: 1 };
    default:
      return { name: "ofx", version: ofxVersion };
  }
}

/** The format a file name suggests, or null when it does not say. */
export function formatFromName(name: string): ImportFormat | null {
  const lower = name.toLowerCase();
  if (lower.endsWith(".csv") || lower.endsWith(".tsv") || lower.endsWith(".txt")) return "CSV";
  if (lower.endsWith(".qfx")) return "QFX";
  if (lower.endsWith(".ofx")) return "OFX";
  if (/\.(mt940|940|sta)$/.test(lower)) return "MT940";
  if (lower.endsWith(".xml")) return "CAMT053";
  return null;
}

/** The format the text itself shows. Banks send MT940 as `.txt` and OFX 2 as
 * `.xml`, so this is asked before the name. A CSV has no mark of its own. */
export function formatFromHead(head: string): ImportFormat | null {
  if (/^:20:/m.test(head) && /^:60[FM]:/m.test(head)) return "MT940";
  if (/<([\w-]+:)?BkToCstmrStmt|iso:20022:tech:xsd:camt\./.test(head)) return "CAMT053";
  if (/^\s*OFXHEADER|<\?OFX|<OFX>/i.test(head)) return "OFX";
  return null;
}

/** OFX 2.x is XML and starts with an XML declaration; 1.x is SGML with an
 * `OFXHEADER` line. The parser version is declared, so this only picks the
 * default the person can change. */
export function guessOfxVersion(head: string): 1 | 2 {
  return /^\s*<\?xml/i.test(head) ? 2 : 1;
}

export type Delimiter = "," | ";" | "\t";
export type AmountStyle = "SIGNED" | "SPLIT";

export const DELIMITER_OPTIONS: readonly { value: Delimiter; label: string }[] = [
  { value: ",", label: "Comma" },
  { value: ";", label: "Semicolon" },
  { value: "\t", label: "Tab" },
];

/** Common date layouts, as chrono `strftime` strings. */
export const DATE_FORMAT_OPTIONS: readonly { value: string; label: string }[] = [
  { value: "%Y-%m-%d", label: "2026-03-31 (year-month-day)" },
  { value: "%d/%m/%Y", label: "31/03/2026 (day/month/year)" },
  { value: "%m/%d/%Y", label: "03/31/2026 (month/day/year)" },
  { value: "%d-%m-%Y", label: "31-03-2026 (day-month-year)" },
];

export interface CsvColumns {
  date: string;
  amount: string;
  debit: string;
  credit: string;
  description: string;
  reference: string;
  payee: string;
  currency: string;
}

export interface CsvSetup {
  delimiter: Delimiter;
  dateFormat: string;
  amountStyle: AmountStyle;
  /** Header names; an empty string means "no such column". */
  columns: CsvColumns;
}

export const EMPTY_COLUMNS: CsvColumns = {
  date: "",
  amount: "",
  debit: "",
  credit: "",
  description: "",
  reference: "",
  payee: "",
  currency: "",
};

export function defaultCsvSetup(): CsvSetup {
  return {
    delimiter: ",",
    dateFormat: "%Y-%m-%d",
    amountStyle: "SIGNED",
    columns: { ...EMPTY_COLUMNS },
  };
}

/** The first line of a file's text, without a byte-order mark. */
export function firstLine(text: string): string {
  const clean = text.replace(/^\uFEFF/, "");
  const end = clean.search(/\r\n|\r|\n/);
  return end === -1 ? clean : clean.slice(0, end);
}

/** Guess the delimiter from a header line: whichever candidate appears most. */
export function detectDelimiter(line: string): Delimiter {
  const counts: [Delimiter, number][] = [
    [",", line.split(",").length - 1],
    [";", line.split(";").length - 1],
    ["\t", line.split("\t").length - 1],
  ];
  counts.sort((a, b) => b[1] - a[1]);
  return counts[0] && counts[0][1] > 0 ? counts[0][0] : ",";
}

/** Split one CSV line into cells, honouring double quotes. */
export function splitCsvLine(line: string, delimiter: Delimiter): string[] {
  const cells: string[] = [];
  let cell = "";
  let quoted = false;
  for (let i = 0; i < line.length; i += 1) {
    const ch = line[i];
    if (quoted) {
      if (ch === '"' && line[i + 1] === '"') {
        cell += '"';
        i += 1;
      } else if (ch === '"') {
        quoted = false;
      } else {
        cell += ch;
      }
    } else if (ch === '"') {
      quoted = true;
    } else if (ch === delimiter) {
      cells.push(cell.trim());
      cell = "";
    } else {
      cell += ch;
    }
  }
  cells.push(cell.trim());
  return cells;
}

/** Header names from a header line: blank and repeated names are dropped,
 * because a mapping can only point at a name that is unique. */
export function parseHeaders(line: string, delimiter: Delimiter): string[] {
  const seen = new Set<string>();
  const headers: string[] = [];
  for (const cell of splitCsvLine(line, delimiter)) {
    if (!cell || seen.has(cell)) continue;
    seen.add(cell);
    headers.push(cell);
  }
  return headers;
}

const GUESSES: { key: keyof CsvColumns; test: RegExp }[] = [
  { key: "date", test: /date|posted|booking/i },
  { key: "debit", test: /debit|withdraw|paid out|money out|outgoing/i },
  { key: "credit", test: /credit|deposit|paid in|money in|incoming/i },
  { key: "amount", test: /^(amount|value|sum|net)\b|amount/i },
  { key: "description", test: /desc|narrat|memo|detail|particular|text/i },
  { key: "reference", test: /ref|cheque|check no/i },
  { key: "payee", test: /payee|merchant|counterpart|beneficiary|name/i },
  { key: "currency", test: /^(currency|ccy)$|currency/i },
];

/** Pre-pick columns whose names are obvious. Anything unsure stays empty so the
 * person chooses; nothing is applied silently. */
export function guessColumns(
  headers: readonly string[],
): Pick<CsvSetup, "columns" | "amountStyle"> {
  const columns: CsvColumns = { ...EMPTY_COLUMNS };
  const taken = new Set<string>();
  for (const { key, test } of GUESSES) {
    const match = headers.find((h) => !taken.has(h) && test.test(h));
    if (match) {
      columns[key] = match;
      taken.add(match);
    }
  }
  const amountStyle: AmountStyle =
    !columns.amount && columns.debit && columns.credit ? "SPLIT" : "SIGNED";
  return { columns, amountStyle };
}

/** What still needs choosing before the file can be checked, or null. */
export function csvSetupProblem(setup: CsvSetup): string | null {
  if (!setup.columns.date) return "Choose the date column.";
  if (setup.amountStyle === "SIGNED") {
    return setup.columns.amount ? null : "Choose the amount column.";
  }
  if (!setup.columns.debit) return "Choose the debit column.";
  if (!setup.columns.credit) return "Choose the credit column.";
  if (setup.columns.debit === setup.columns.credit)
    return "Debit and credit need two different columns.";
  return null;
}

/** The `mapping` the stage command takes for a CSV. */
export function buildCsvMapping(setup: CsvSetup, currencyDefault: string): JsonRecord {
  const c = setup.columns;
  const columns: JsonRecord = { booking_date: c.date };
  if (setup.amountStyle === "SIGNED") {
    columns.amount = c.amount;
  } else {
    columns.debit = c.debit;
    columns.credit = c.credit;
  }
  if (c.description) columns.description = c.description;
  if (c.reference) columns.reference = c.reference;
  if (c.payee) columns.payee = c.payee;
  if (c.currency) columns.currency = c.currency;
  const mapping: JsonRecord = {
    encoding: "utf-8",
    delimiter: setup.delimiter,
    has_header: true,
    date_format: setup.dateFormat,
    decimal_separator: ".",
    amount_mode: setup.amountStyle,
    columns,
    currency_default: currencyDefault,
  };
  if (setup.amountStyle === "SIGNED") mapping.sign_rule = { negative_is_debit: true };
  return mapping;
}

// ---------------------------------------------------------------------------
// staging
// ---------------------------------------------------------------------------

/** How many times the columns of one CSV can be changed after a check. */
export const MAX_COLUMN_CHANGES = 20;

/** The server pins the format and the mapping to the file's hash, so a changed
 * one needs different bytes. We append `n` trailing newlines (n = the number of
 * changes so far). Every parser ignores trailing blank lines; data bytes are
 * never altered. */
export function appendNewlines(bytes: Uint8Array, n: number): Uint8Array {
  if (n <= 0) return bytes;
  const out = new Uint8Array(bytes.length + n);
  out.set(bytes);
  out.fill(10, bytes.length);
  return out;
}

export interface StageInput {
  /** Trailing newlines to append; see {@link appendNewlines}. */
  extraNewlines?: number;
  file: File;
  bankAccountId: string;
  currency: string;
  format: ImportFormat;
  ofxVersion: 1 | 2;
  csv: CsvSetup;
  bookId: string | null;
}

export interface StagedImport {
  importId: string;
  parsed: number | null;
  malformed: number | null;
}

async function runCommand(
  operation: string,
  payload: JsonRecord,
  options: CallOptions,
): Promise<Record<string, unknown>> {
  const key = commandIdempotencyKey(`${operation}:${activeTenantId() ?? "default"}`, payload);
  let result;
  try {
    result = await financeV2Api.commandWithRecovery(operation, payload, key, options);
  } catch (error) {
    if (error instanceof ApiError && error.status >= 400 && error.status < 500) {
      throw new Error(fileRefusal(error.message));
    }
    throw error;
  }
  if (!succeeded(result)) throw new Error(fileRefusal(failureMessage(result)));
  return resultOf(result);
}

const count = (value: unknown): number | null => (typeof value === "number" ? value : null);

/** Stage the file (inline or through evidence by size), then parse it. Nothing
 * reaches the ledger: the person reviews the rows and commits separately. */
export async function stageAndParse(
  input: StageInput,
  options: CallOptions = {},
): Promise<StagedImport> {
  const extra = Math.max(0, input.extraNewlines ?? 0);
  const parser = parserOf(input.format, input.ofxVersion);
  const path = stagePath(input.file.size + extra);
  if (path === "too_large") {
    throw new Error("That file is over 4 MB. Split it by date range and import each part.");
  }
  if (input.file.size === 0) throw new Error("That file is empty.");

  const payload: JsonRecord = {
    bank_account_id: input.bankAccountId,
    source_kind: input.format,
    source_name: input.file.name,
    parser_name: parser.name,
    parser_version: parser.version,
    mapping: input.format === "CSV" ? buildCsvMapping(input.csv, input.currency) : {},
    // The person checks the lines first; without this the server commits them.
    review: true,
  };

  if (path === "inline") {
    payload.content = Array.from(
      appendNewlines(new Uint8Array(await readBuffer(input.file)), extra),
    );
  } else {
    const upload =
      extra > 0
        ? new File([input.file, "\n".repeat(extra)], input.file.name, { type: input.file.type })
        : input.file;
    const object = await accountingApi.uploadMedia(upload);
    const registered = await registerEvidence(
      {
        document_type: "BANK_STATEMENT",
        source_media_object_id: object.id,
        source_bucket: object.bucket,
        source_object_key: object.object_key,
        checksum_sha256: object.checksum_sha256,
        size_bytes: object.size_bytes,
        book_id: input.bookId,
        detail: { original_filename: object.original_filename ?? input.file.name },
      },
      commandIdempotencyKey("banking.statement.evidence", {
        media: object.id,
        checksum: object.checksum_sha256,
      }),
      options,
    );
    if (!succeeded(registered)) throw new Error(failureMessage(registered));
    const evidenceId = resultOf(registered).evidence_id;
    if (typeof evidenceId !== "string" || !evidenceId) {
      throw new Error("The statement was uploaded but could not be registered. Try again.");
    }
    payload.evidence_id = evidenceId;
  }

  const staged = await runCommand("banking.import.stage", payload, options);
  const importId = typeof staged.import_id === "string" ? staged.import_id : "";
  if (!importId) throw new Error("The statement was not staged. Try again.");
  const parsed = await runCommand("banking.import.parse", { import_id: importId }, options);
  return { importId, parsed: count(parsed.parsed), malformed: count(parsed.malformed) };
}

export interface CommitSummary {
  committed: number | null;
  deduplicated: number | null;
  malformed: number | null;
  /** Lines the workspace's own rules posted. Null when it could not be read. */
  postedByRules: number | null;
}

export async function commitImport(
  importId: string,
  options: CallOptions = {},
): Promise<CommitSummary> {
  const out = await runCommand("banking.import.commit", { import_id: importId }, options);
  // The lines are in either way, so failing to read this fails nothing.
  const found = await getImport(importId, options).catch(() => null);
  return {
    committed: count(out.committed),
    deduplicated: count(out.deduplicated),
    malformed: count(out.malformed),
    postedByRules: count(found?.posted_by_rules),
  };
}

// ---------------------------------------------------------------------------
// review: staged rows
// ---------------------------------------------------------------------------

export type StagedStatus = "PARSED" | "MALFORMED" | "DUPLICATE" | "COMMITTED";

export interface StagedRow {
  row_index: number;
  status: StagedStatus;
  booking_date: string | null;
  /** Monetary string, exact. */
  amount: string | null;
  currency: string | null;
  direction: string | null;
  description: string | null;
  reference: string | null;
  payee: string | null;
  parse_error: string | null;
}

/** `banking/list_staged_rows`: what a parse produced, before commit. */
export async function listStagedRows(
  params: { import_id: string; status?: StagedStatus; limit?: number; cursor?: string },
  options: CallOptions = {},
): Promise<Page<StagedRow>> {
  const qs = new URLSearchParams({ import_id: params.import_id });
  if (params.status) qs.set("status", params.status);
  if (params.limit) qs.set("limit", String(params.limit));
  if (params.cursor) qs.set("cursor", params.cursor);
  const page = unwrapV2Read<Partial<Page<StagedRow>>>(
    await requestJson<unknown>(
      `/api/v2/finance/reads/banking/list_staged_rows?${qs.toString()}`,
      {},
      options,
    ),
  );
  return { items: page.items ?? [], next_cursor: page.next_cursor ?? null };
}

/** `banking/get_import`. `posted_by_rules` is final once the commit answered. */
const getImport = async (importId: string, options: CallOptions) =>
  unwrapV2Read<{ assumptions?: unknown; posted_by_rules?: unknown } | null>(
    await requestJson<unknown>(
      `/api/v2/finance/reads/banking/get_import?import_id=${encodeURIComponent(importId)}`,
      {},
      options,
    ),
  );

/** What the server noted while it read the file. */
export async function importNotes(importId: string, options: CallOptions = {}): Promise<unknown[]> {
  const found = await getImport(importId, options);
  return Array.isArray(found?.assumptions) ? found.assumptions : [];
}

export interface StagedReview {
  rows: StagedRow[];
  /** More rows exist than were loaded. */
  truncated: boolean;
}

/** Load staged rows in pages, up to a bound. */
export async function loadStagedRows(
  importId: string,
  options: CallOptions = {},
): Promise<StagedReview> {
  const rows: StagedRow[] = [];
  let cursor: string | undefined;
  for (let page = 0; page < REVIEW_MAX_PAGES; page += 1) {
    const res = await listStagedRows(
      { import_id: importId, limit: REVIEW_PAGE_SIZE, cursor },
      options,
    );
    rows.push(...res.items);
    if (!res.next_cursor) return { rows, truncated: false };
    cursor = res.next_cursor;
  }
  return { rows, truncated: true };
}

export interface ReviewCounts {
  parsed: number;
  malformed: number;
  duplicate: number;
}

/** Counts for the review. When the load was cut short, the parse totals are
 * the authoritative ones for parsed and malformed rows. */
export function reviewCounts(review: StagedReview, parse: StagedImport | null): ReviewCounts {
  const fromRows: ReviewCounts = { parsed: 0, malformed: 0, duplicate: 0 };
  for (const row of review.rows) {
    if (row.status === "MALFORMED") fromRows.malformed += 1;
    else if (row.status === "DUPLICATE") fromRows.duplicate += 1;
    else fromRows.parsed += 1;
  }
  if (review.truncated && parse?.parsed != null && parse.malformed != null) {
    return { parsed: parse.parsed, malformed: parse.malformed, duplicate: fromRows.duplicate };
  }
  return fromRows;
}

/** The sentence a row's state needs, so status never rests on colour. */
export function rowStateText(row: Pick<StagedRow, "status" | "parse_error">): string {
  if (row.status === "MALFORMED") {
    return `Skipped: ${row.parse_error ? rowProblem(row.parse_error) : "could not be read"}`;
  }
  if (row.status === "DUPLICATE") return "Skipped: already imported";
  return "Ready to commit";
}
