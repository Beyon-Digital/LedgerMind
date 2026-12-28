//! From a file a person picked to payments in the books: any file a bank hands
//! out is read here or by the server's text reader, and what was read goes
//! through the same checked import as a bank's own file.

import {
  ApiError,
  commandIdempotencyKey,
  readStatementRows,
  readStatementText,
  readingToCsv,
  READING_COLUMNS,
  requestJson,
  sheetRows,
  type MediaObject,
  type StatementReading,
} from "@finops/api-client";

import { uploadDocument, type PickedDocument } from "./documents";
import { registerEvidence } from "./money-out";
import { read } from "./items";
import {
  EMPTY_COLUMNS,
  checkStatement,
  commitStatement,
  detectDelimiter,
  formatFromHead,
  formatFromName,
  readStatement,
  splitCsvLine,
  type StatementFile,
} from "./statement-file";

export type Opened =
  | {
      kind: "read";
      name: string;
      reading: StatementReading;
      /** The original in the vault, when it went there to be read. */
      mediaId: string | null;
    }
  /** A bank's own format, or a CSV whose columns a person has to name. */
  | { kind: "ask"; file: PickedDocument }
  /** Read, and there are no payments in it. */
  | { kind: "none"; name: string };

/** What went wrong, for a person to put right. */
export class StatementUnreadable extends Error {}

const REFUSED: Record<string, string> = {
  DOCUMENT_ENCRYPTED:
    "This PDF is locked with a password. Save a copy without it, then add that.",
  UNSUPPORTED_MEDIA_TYPE:
    "This kind of file can’t be read. Download the statement as PDF, Excel or CSV.",
  DOCUMENT_INVALID: "This file is damaged. Download it from the bank again.",
  DOCUMENT_LIMIT_EXCEEDED:
    "This file is too long. Download a shorter period and add each one.",
  DOCUMENT_TIMEOUT:
    "Reading this took too long. Download a shorter period and add each one.",
  DOCUMENT_PROCESSOR_BUSY: "The reader is busy. Try again in a minute.",
  OCR_MODELS_UNAVAILABLE:
    "Photos can’t be read here. Add the PDF, Excel or CSV from your bank.",
};

/** The text of a stored file, as the server reads it. */
async function textOf(mediaId: string): Promise<string> {
  try {
    const { extraction } = await requestJson<{ extraction: { text: string } }>(
      `/api/v1/media/${encodeURIComponent(mediaId)}/extract`,
      { method: "POST" },
    );
    return extraction.text;
  } catch (error) {
    const words =
      error instanceof ApiError && error.code ? REFUSED[error.code] : undefined;
    throw words ? new StatementUnreadable(words) : error;
  }
}

function fromText(text: string): StatementReading {
  const sheets = /^\[Sheet: .+\]$/m.test(text) ? sheetRows(text) : [];
  for (const rows of sheets) {
    const reading = readStatementRows(rows);
    if (reading && reading.payments.length > 0) return reading;
  }
  return readStatementText(text);
}

function fromCsv(file: StatementFile): StatementReading | null {
  const text = new TextDecoder().decode(file.bytes);
  const lines = text.split(/\r?\n/);
  // The line with the most columns tells the delimiter; a title above it has none.
  const widest = lines
    .slice(0, 40)
    .reduce(
      (a, b) => (b.split(/[,;\t]/).length > a.split(/[,;\t]/).length ? b : a),
      "",
    );
  const delimiter = detectDelimiter(widest);
  return readStatementRows(lines.map((line) => splitCsvLine(line, delimiter)));
}

/** Reads a stored file as a statement: one already in Documents, for example. */
export async function openStored(
  mediaId: string,
  name: string,
): Promise<Opened> {
  const reading = fromText(await textOf(mediaId));
  return reading.payments.length > 0
    ? { kind: "read", name, reading, mediaId }
    : { kind: "none", name };
}

export async function openStatement(picked: PickedDocument): Promise<Opened> {
  const format = formatFromName(picked.name);
  if (format !== null || /\.(txt|tsv)$/i.test(picked.name)) {
    const file = await readStatement(picked);
    const told = formatFromHead(file.head) ?? format ?? "CSV";
    if (told !== "CSV") return { kind: "ask", file: picked };
    const reading = fromCsv(file);
    return reading && reading.payments.length > 0 && reading.unread === 0
      ? { kind: "read", name: picked.name, reading, mediaId: null }
      : { kind: "ask", file: picked };
  }
  const media = await uploadDocument(picked);
  const opened = await openStored(
    media.id,
    media.original_filename ?? picked.name,
  );
  if (opened.kind === "read") void keepOriginal(media);
  return opened;
}

export interface KnownAccount {
  bank_account_id: string;
  display_name: string;
  currency: string;
  /** The last digits kept, when there are any. */
  last4: string;
}

/** The accounts a statement can go to, with the digits that tell them apart. */
export async function knownAccounts(
  options: { signal?: AbortSignal } = {},
): Promise<KnownAccount[]> {
  const out = await read<{
    items: {
      bank_account_id: string;
      display_name: string;
      currency: string;
      status: string;
      external_ref_masked: string | null;
    }[];
  }>("banking/list_accounts", {}, options);
  return out.items
    .filter((account) => account.status === "ACTIVE")
    .map((account) => ({
      bank_account_id: account.bank_account_id,
      display_name: account.display_name,
      currency: account.currency,
      last4: (account.external_ref_masked ?? "").replace(/\D/g, "").slice(-4),
    }));
}

/** Imports what was read. The original stays in Documents beside it. */
export async function addPayments(input: {
  name: string;
  reading: StatementReading;
  mediaId: string | null;
  account: { bank_account_id: string; currency: string };
  bookId: string | null;
}): Promise<{ added: number; already: number }> {
  const bytes = new TextEncoder().encode(readingToCsv(input.reading));
  const staged = await checkStatement({
    file: {
      name: `${input.name.replace(/\.[^.]+$/, "")} payments.csv`,
      mimeType: "text/csv",
      bytes,
      head: "",
    },
    bankAccountId: input.account.bank_account_id,
    currency: input.account.currency,
    format: "CSV",
    ofxVersion: 1,
    csv: {
      delimiter: ",",
      dateFormat: "%Y-%m-%d",
      amountStyle: "SPLIT",
      columns: {
        ...EMPTY_COLUMNS,
        date: READING_COLUMNS.date,
        payee: READING_COLUMNS.payee,
        description: READING_COLUMNS.description,
        reference: READING_COLUMNS.reference,
        debit: READING_COLUMNS.debit,
        credit: READING_COLUMNS.credit,
      },
      lineName: READING_COLUMNS.id,
    },
    bookId: input.bookId,
    extraNewlines: 0,
  });
  if ((staged.malformed ?? 0) > 0)
    throw new StatementUnreadable(
      "Some of these payments could not be added, so none were. Try the bank’s Excel or CSV file.",
    );
  const done = await commitStatement(staged.importId);
  return { added: done.committed ?? 0, already: done.deduplicated ?? 0 };
}

/** Keeps the original as a bank statement in Documents. Best effort: the
 * payments do not wait for it. */
async function keepOriginal(media: MediaObject): Promise<void> {
  await registerEvidence(
    {
      document_type: "BANK_STATEMENT",
      source_media_object_id: media.id,
      source_bucket: media.bucket,
      source_object_key: media.object_key,
      checksum_sha256: media.checksum_sha256,
      size_bytes: media.size_bytes,
      book_id: null,
      detail: { original_filename: media.original_filename ?? null },
    },
    commandIdempotencyKey("banking.statement.evidence", {
      media: media.id,
      checksum: media.checksum_sha256,
    }),
  ).catch(() => undefined);
}
