//! Bringing a bank statement file in: what kind of file it is, which column is
//! which, the check the server makes, and the import itself. The rules and words
//! are the web's (`features/banking/{bankingImport,statementWords}`). Nothing is
//! imported until the person has seen the lines. Amounts stay exact text.

import * as FileSystem from "expo-file-system/legacy";
import {
  commandIdempotencyKey,
  financeV2Api,
  formatAmount,
  type CallOptions,
  type JsonRecord,
} from "@finops/api-client";

import { uuid } from "./attempt-key";
import { uploadDocument, type PickedDocument } from "./documents";
import { read, readPage } from "./items";
import { registerEvidence } from "./money-out";
import { CommandRefused } from "./standard";
import { activeTenantId } from "./workspace";

/** Largest file the stage command takes inline, and the largest it takes. */
const INLINE_LIMIT_BYTES = 8 * 1024;
export const MAX_STATEMENT_BYTES = 4 * 1024 * 1024;
export const TOO_LARGE =
  "That file is over 4 MB. Split it by date range and import each part.";

// ---------------------------------------------------------------------------
// from the picker to the import screen
// ---------------------------------------------------------------------------

let handed: PickedDocument | null = null;

/** Hands a picked file to the import screen. It is not a route parameter, so a
 * link can never choose a file for the person. */
export function handStatement(file: PickedDocument): void {
  handed = file;
}

export function takeStatement(): PickedDocument | null {
  const file = handed;
  handed = null;
  return file;
}

export interface StatementFile {
  name: string;
  mimeType?: string;
  bytes: Uint8Array;
  /** The start of the file as text: enough to see the header line. */
  head: string;
}

export async function readStatement(
  file: PickedDocument,
): Promise<StatementFile> {
  if ((file.size ?? 0) > MAX_STATEMENT_BYTES) throw new Error(TOO_LARGE);
  let text: string;
  try {
    text = globalThis.atob(
      await FileSystem.readAsStringAsync(file.uri, { encoding: "base64" }),
    );
  } catch {
    throw new Error("That file could not be read.");
  }
  if (text.length > MAX_STATEMENT_BYTES) throw new Error(TOO_LARGE);
  if (text.length === 0) throw new Error("That file is empty.");
  const bytes = Uint8Array.from(text, (char) => char.charCodeAt(0));
  return {
    name: file.name,
    mimeType: file.mimeType,
    bytes,
    head: new TextDecoder().decode(bytes.subarray(0, 64 * 1024)),
  };
}

function toBase64(bytes: Uint8Array): string {
  let text = "";
  for (let i = 0; i < bytes.length; i += 0x2000)
    text += String.fromCharCode(...bytes.subarray(i, i + 0x2000));
  return globalThis.btoa(text);
}

// ---------------------------------------------------------------------------
// the web's rules
// ---------------------------------------------------------------------------

export type ImportFormat = "CSV" | "OFX" | "QFX" | "MT940" | "CAMT053";

export const FORMAT_OPTIONS: readonly { value: ImportFormat; label: string }[] =
  [
    { value: "CSV", label: "CSV file" },
    { value: "OFX", label: "OFX file" },
    { value: "QFX", label: "QFX file" },
    { value: "MT940", label: "MT940 file" },
    { value: "CAMT053", label: "CAMT.053 file" },
  ];

/** The parser each format declares. The server reads no other for it. */
function parserOf(
  format: ImportFormat,
  ofxVersion: 1 | 2,
): { name: string; version: number } {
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
  if (
    lower.endsWith(".csv") ||
    lower.endsWith(".tsv") ||
    lower.endsWith(".txt")
  )
    return "CSV";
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
  if (/<([\w-]+:)?BkToCstmrStmt|iso:20022:tech:xsd:camt\./.test(head))
    return "CAMT053";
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

export const DELIMITER_OPTIONS: readonly { value: Delimiter; label: string }[] =
  [
    { value: ",", label: "Comma" },
    { value: ";", label: "Semicolon" },
    { value: "\t", label: "Tab" },
  ];

/** Common date layouts, as chrono `strftime` strings. */
export const DATE_FORMAT_OPTIONS: readonly { value: string; label: string }[] =
  [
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
  /** The column that names each line for good, so it is imported once. */
  lineName?: string;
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

const DAY_STYLES: readonly {
  format: string;
  test: RegExp;
  /** Which of its parts are the month and the day. */
  month: number;
  day: number;
}[] = [
  { format: "%Y-%m-%d", test: /^(\d{4})-(\d{2})-(\d{2})$/, month: 2, day: 3 },
  { format: "%d/%m/%Y", test: /^(\d{2})\/(\d{2})\/(\d{4})$/, month: 2, day: 1 },
  { format: "%m/%d/%Y", test: /^(\d{2})\/(\d{2})\/(\d{4})$/, month: 1, day: 2 },
  { format: "%d-%m-%Y", test: /^(\d{2})-(\d{2})-(\d{4})$/, month: 2, day: 1 },
];

/** The date layout these values prove, or "" when they do not: 20/12/2026 can
 * only be a day first, 01/02/2026 could be either, and then a person says. */
export function provenDateFormat(values: readonly string[]): string {
  const read = values.flatMap((value) => {
    const fits = DAY_STYLES.filter(({ test, month, day }) => {
      const parts = test.exec(value.trim());
      return parts && Number(parts[month]) <= 12 && Number(parts[day]) <= 31;
    }).map((style) => style.format);
    return fits.length > 0 ? [{ value: value.trim(), fits }] : [];
  });
  const [first] = read;
  if (!first) return "";
  const all = first.fits.filter((format) =>
    read.every((row) => row.fits.includes(format)),
  );
  if (all.length !== 1) return "";
  // Day first with dashes has no rival here, but could be month first: it needs
  // a day past twelve all the same.
  return all[0] === "%d-%m-%Y" &&
    !read.some((row) => Number(row.value.slice(0, 2)) > 12)
    ? ""
    : all[0]!;
}

/** The values of one column, from the part of the file read so far. */
export function columnValues(
  head: string,
  delimiter: Delimiter,
  column: string,
): string[] {
  const [header = "", ...rows] = head
    .replace(/^\uFEFF/, "")
    .split(/\r\n|\r|\n/);
  const at = splitCsvLine(header, delimiter).indexOf(column);
  return at === -1
    ? []
    : rows
        .slice(0, 500)
        .map((row) => splitCsvLine(row, delimiter)[at] ?? "")
        .filter(Boolean);
}

/** Everything the file itself says about how to read it. */
export function readCsvSetup(
  head: string,
  delimiter: Delimiter,
): Pick<CsvSetup, "columns" | "amountStyle" | "dateFormat"> {
  const guessed = guessColumns(parseHeaders(firstLine(head), delimiter));
  return {
    ...guessed,
    dateFormat: provenDateFormat(
      columnValues(head, delimiter, guessed.columns.date),
    ),
  };
}

/** What still needs choosing before the file can be checked, or null. */
export function csvSetupProblem(setup: CsvSetup): string | null {
  if (!setup.columns.date) return "Choose the date column.";
  if (!setup.dateFormat) return "Choose how the dates look.";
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
export function buildCsvMapping(
  setup: CsvSetup,
  currencyDefault: string,
): JsonRecord {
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
  if (setup.lineName) columns.provider_ref = setup.lineName;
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
  if (setup.amountStyle === "SIGNED")
    mapping.sign_rule = { negative_is_debit: true };
  return mapping;
}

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

const WRONG_FORMAT = "Check the import format.";

const FILE_REFUSALS: ReadonlyArray<[RegExp, string]> = [
  // MT940
  [/mt940_no_statement/, `This is not an MT940 file. ${WRONG_FORMAT}`],
  [
    /mt940_statement_reference_missing/,
    "The start of this MT940 file is missing. Download it again.",
  ],
  [
    /mt940_(opening|closing)_balance_missing/,
    "The $1 balance is missing, so the file is incomplete. Download it again.",
  ],
  [
    /mt940_(opening|closing)_balance_invalid/,
    "The $1 balance could not be read. Download the file again.",
  ],
  [
    /mt940_balance_currencies_differ/,
    "The opening and closing balances are in different currencies.",
  ],
  // CAMT.053
  [
    /camt053_(xml_malformed|not_a_document|namespace_missing)/,
    `This is not a CAMT.053 file. ${WRONG_FORMAT}`,
  ],
  [
    /camt053_not_a_statement/,
    "This CAMT file is not a statement. Ask your bank for CAMT.053.",
  ],
  [/camt053_no_statement/, "There is no statement in this file."],
  [
    /camt053_unsupported_version/,
    "This kind of CAMT file can’t be read. Ask your bank for CAMT.053, version 2 or later.",
  ],
  [
    /camt053_doctype_forbidden/,
    "This file holds instructions a statement never has, so it was not read.",
  ],
  [
    /camt053_(too_deep|too_large)|too_many_rows|content_too_large/,
    "This file is too large. Split it by date range and import each part.",
  ],
  // OFX and any format
  [
    /xml_malformed|xml_unclosed_stmttrn/,
    `This file is not complete OFX. ${WRONG_FORMAT}`,
  ],
  [
    /content_not_utf8/,
    "This file’s text could not be read. Save it as UTF-8 and try again.",
  ],
  [/content_empty/, "That file is empty."],
  [
    /unknown_parser|parser_kind_mismatch/,
    "This format can’t be imported here yet.",
  ],
  [/account_closed/, "That bank account is closed. Choose another."],
  [/capability:/, "You do not have permission to import statements."],
];

function worded(
  rules: ReadonlyArray<[RegExp, string]>,
  text: string,
): string | null {
  for (const [pattern, words] of rules) {
    const match = pattern.exec(text);
    if (match) return words.replace("$1", match[1] ?? "");
  }
  return null;
}

/** Why a file was refused; text that is not a known reason stays as it is. */
export function fileRefusal(text: string): string {
  const words = worded(FILE_REFUSALS, text);
  if (!words) return text;
  // One file can hold several statements; say which when it is not the first.
  const statement = /:statement(\d+)/.exec(text)?.[1];
  return statement && statement !== "1"
    ? `Statement ${statement}: ${words}`
    : words;
}

const ROW_PROBLEMS: ReadonlyArray<[RegExp, string]> = [
  [/^status:not_booked/, "not booked by the bank yet"],
  [/^amount_ambiguous/, "both a debit and a credit"],
  [
    /^(amount|debit|credit):missing|^(ofx_)?amount_empty|:(ofx_)?amount_empty/,
    "no amount",
  ],
  [/^(amount|debit|credit):/, "the amount could not be read"],
  [/^booking_date:missing/, "no date"],
  [/^(booking|value)_date:/, "the date could not be read"],
  [/^currency:/, "the currency is missing or unknown"],
  [/^direction:/, "it does not say money in or out"],
];

/** Why one row was skipped. The server joins several reasons with commas. */
export function rowProblem(reason: string): string {
  // Reasons are codes; anything written as a sentence is already words.
  if (!/^[a-z_]+(:|$)/.test(reason)) return reason;
  const words = reason
    .split(",")
    .map((part) => worded(ROW_PROBLEMS, part.trim()))
    .filter((part): part is string => part !== null);
  return words.length > 0
    ? [...new Set(words)].join(", ")
    : "could not be read";
}

export interface BalanceNote {
  tone: "warning" | "neutral";
  text: string;
}

const UNCHECKED: Record<string, string> = {
  malformed_rows: "some rows could not be read",
  no_opening_balance: "the file has no opening balance",
  no_closing_balance: "the file has no closing balance",
  mixed_currencies: "it mixes currencies",
};

/** What the server found when it added the lines up, from the import's
 * `assumptions`. A file that adds up needs no word. */
export function balanceNotes(
  assumptions: readonly unknown[],
  currency: string,
): BalanceNote[] {
  const notes = assumptions.filter(
    (note): note is string => typeof note === "string",
  );
  const several =
    notes.filter((note) => note.startsWith("balance_")).length > 1;
  return notes.flatMap((note): BalanceNote[] => {
    const mismatch =
      /^balance_mismatch:statement(\d+):expected:([^:]+):computed:([^:]+)$/.exec(
        note,
      );
    const unchecked = /^balance_unchecked:statement(\d+):(\w+)$/.exec(note);
    const which = (n: string | undefined) =>
      several ? `Statement ${n}: ` : "";
    if (mismatch) {
      const [, n, expected, computed] = mismatch;
      return [
        {
          tone: "warning",
          text: `${which(n)}The lines come to ${formatAmount(computed, currency)}, but the bank’s closing balance is ${formatAmount(expected, currency)}. Lines may be missing.`,
        },
      ];
    }
    if (unchecked) {
      const why = UNCHECKED[unchecked[2]!];
      return [
        {
          tone: "neutral",
          text: `${which(unchecked[1])}The closing balance was not checked${why ? `: ${why}` : ""}.`,
        },
      ];
    }
    return [];
  });
}

// ---------------------------------------------------------------------------
// checking and importing
// ---------------------------------------------------------------------------

export interface StageInput {
  file: StatementFile;
  bankAccountId: string;
  currency: string;
  format: ImportFormat;
  ofxVersion: 1 | 2;
  csv: CsvSetup;
  bookId: string | null;
  /** Trailing newlines to append; see {@link appendNewlines}. */
  extraNewlines: number;
}

export interface StagedImport {
  importId: string;
  parsed: number | null;
  malformed: number | null;
}

const count = (value: unknown): number | null =>
  typeof value === "number" ? value : null;

/** The key is made from the content, so the same file sent again after a lost
 * answer is the same import. */
async function runImport(
  operation: string,
  payload: JsonRecord,
): Promise<Record<string, unknown>> {
  const { receipt } = await financeV2Api.commandWithRecovery(
    operation,
    payload,
    commandIdempotencyKey(
      `${operation}:${activeTenantId() ?? "default"}`,
      payload,
    ),
  );
  if (receipt?.state !== "SUCCEEDED")
    throw new CommandRefused(
      fileRefusal(
        receipt?.error_reason ??
          receipt?.error_code ??
          "It did not go through. Nothing was imported.",
      ),
    );
  return (receipt.result ?? {}) as Record<string, unknown>;
}

/** Larger files go to the vault first and are named by their evidence. */
async function storeStatement(
  file: StatementFile,
  bytes: Uint8Array,
  bookId: string | null,
): Promise<string> {
  const uri = `${FileSystem.cacheDirectory ?? ""}statement-${uuid()}`;
  await FileSystem.writeAsStringAsync(uri, toBase64(bytes), {
    encoding: "base64",
  });
  try {
    const media = await uploadDocument({
      uri,
      name: file.name,
      mimeType: file.mimeType,
      size: bytes.length,
    });
    const { receipt } = await registerEvidence(
      {
        document_type: "BANK_STATEMENT",
        source_media_object_id: media.id,
        source_bucket: media.bucket,
        source_object_key: media.object_key,
        checksum_sha256: media.checksum_sha256,
        size_bytes: media.size_bytes,
        book_id: bookId,
        detail: { original_filename: media.original_filename ?? file.name },
      },
      commandIdempotencyKey("banking.statement.evidence", {
        media: media.id,
        checksum: media.checksum_sha256,
      }),
    );
    const id = (receipt?.result as { evidence_id?: unknown } | null)
      ?.evidence_id;
    if (receipt?.state !== "SUCCEEDED" || typeof id !== "string" || !id)
      throw new Error("The statement could not be stored. Try again.");
    return id;
  } finally {
    await FileSystem.deleteAsync(uri, { idempotent: true }).catch(
      () => undefined,
    );
  }
}

/** Sends the file and has the server read it. Nothing is imported yet. */
export async function checkStatement(input: StageInput): Promise<StagedImport> {
  const { file } = input;
  const bytes = appendNewlines(file.bytes, input.extraNewlines);
  if (bytes.length > MAX_STATEMENT_BYTES) throw new Error(TOO_LARGE);
  const parser = parserOf(input.format, input.ofxVersion);
  const payload: JsonRecord = {
    bank_account_id: input.bankAccountId,
    source_kind: input.format,
    source_name: file.name,
    parser_name: parser.name,
    parser_version: parser.version,
    mapping:
      input.format === "CSV" ? buildCsvMapping(input.csv, input.currency) : {},
    // The person checks the lines first; without this the server commits them.
    review: true,
  };
  if (bytes.length <= INLINE_LIMIT_BYTES) payload.content = Array.from(bytes);
  else payload.evidence_id = await storeStatement(file, bytes, input.bookId);
  const staged = await runImport("banking.import.stage", payload);
  const importId = typeof staged.import_id === "string" ? staged.import_id : "";
  if (!importId) throw new Error("The statement was not read. Try again.");
  const parsed = await runImport("banking.import.parse", {
    import_id: importId,
  });
  return {
    importId,
    parsed: count(parsed.parsed),
    malformed: count(parsed.malformed),
  };
}

export async function commitStatement(importId: string) {
  const out = await runImport("banking.import.commit", { import_id: importId });
  return {
    committed: count(out.committed),
    deduplicated: count(out.deduplicated),
    malformed: count(out.malformed),
  };
}

const REVIEW_PAGES = 20;

export interface StagedReview {
  rows: StagedRow[];
  /** More rows exist than were loaded. */
  truncated: boolean;
}

export async function loadStagedRows(
  importId: string,
  options: CallOptions = {},
): Promise<StagedReview> {
  const loaded: StagedRow[] = [];
  let cursor: string | null = null;
  for (let page = 0; page < REVIEW_PAGES; page += 1) {
    const next: { items: StagedRow[]; next_cursor: string | null } =
      await readPage<StagedRow>(
        "banking/list_staged_rows",
        { import_id: importId, limit: 100, cursor },
        options,
      );
    loaded.push(...next.items);
    if (!next.next_cursor) return { rows: loaded, truncated: false };
    cursor = next.next_cursor;
  }
  return { rows: loaded, truncated: true };
}

/** What the server noted while it read the file. */
export async function importNotes(
  importId: string,
  options: CallOptions = {},
): Promise<unknown[]> {
  const found = await read<{ assumptions?: unknown } | null>(
    "banking/get_import",
    { import_id: importId },
    options,
  );
  return Array.isArray(found?.assumptions) ? found.assumptions : [];
}

export interface ReviewCounts {
  parsed: number;
  malformed: number;
  duplicate: number;
}

/** Counts for the review. When the load was cut short, the parse totals are
 * the authoritative ones for parsed and malformed rows. */
export function reviewCounts(
  review: StagedReview,
  parse: StagedImport | null,
): ReviewCounts {
  const fromRows: ReviewCounts = { parsed: 0, malformed: 0, duplicate: 0 };
  for (const row of review.rows) {
    if (row.status === "MALFORMED") fromRows.malformed += 1;
    else if (row.status === "DUPLICATE") fromRows.duplicate += 1;
    else fromRows.parsed += 1;
  }
  if (review.truncated && parse?.parsed != null && parse.malformed != null) {
    return {
      parsed: parse.parsed,
      malformed: parse.malformed,
      duplicate: fromRows.duplicate,
    };
  }
  return fromRows;
}

/** The sentence a row's state needs, so status never rests on colour. */
export function rowStateText(
  row: Pick<StagedRow, "status" | "parse_error">,
): string {
  if (row.status === "MALFORMED") {
    return `Skipped: ${row.parse_error ? rowProblem(row.parse_error) : "could not be read"}`;
  }
  if (row.status === "DUPLICATE") return "Skipped: already imported";
  return "Ready to import";
}
