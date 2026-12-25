import { ApiError } from "./errors";
import { requestJson } from "./http";
import type { CallOptions } from "./http";
import { financeV2Api, unwrapV2Read } from "./finance-v2";
import type { JsonRecord, JsonValue } from "./finance-v2";
import { keyedByContent } from "./idempotency";
import { rawUpload } from "./upload";
import type { MediaObject } from "./types";

export interface ExtractionJob {
  job_id: string;
  evidence_id: string;
  evidence_version_id: string;
  state: "QUEUED" | "LEASED" | "SUCCEEDED" | "DEAD" | "CANCELLED";
  run_id: string | null;
  last_error_code: string | null;
  last_error_reason: string | null;
  attempts: number;
}

export interface DocumentLine {
  description: string;
  quantity: string;
  unit_price: string;
}

export interface DocumentSourceBinding {
  evidenceId: string;
  evidenceVersionId?: string | null;
  sourceRefs?: unknown;
  originalMediaId?: string | null;
  originalChecksum?: string | null;
}

const UUID = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
const sourceUnavailable = () =>
  new Error(
    "The source for this extraction version is unavailable. Reopen Documents or retry; a different version will not be shown.",
  );

/** Resolve the immutable source the run actually read. Provenance fields
 * can be caller-authored; only the canonical version establishes its media. */
async function sourceMedia(
  binding: DocumentSourceBinding,
  options: CallOptions = {},
): Promise<string> {
  if (!binding.evidenceVersionId) {
    if (binding.originalMediaId && UUID.test(binding.originalMediaId))
      return binding.originalMediaId;
    throw sourceUnavailable();
  }
  let cursor: string | undefined;
  const seen = new Set<string>();
  for (let page = 0; page < 20; page += 1) {
    const params = new URLSearchParams({
      evidence_id: binding.evidenceId,
      limit: "100",
    });
    if (cursor) params.set("cursor", cursor);
    const result = unwrapV2Read<{
      versions: {
        version_id: string;
        evidence_id: string;
        media_object_id: string | null;
        content_checksum: string;
      }[];
      next_cursor: string | null;
    }>(
      await requestJson(
        `/api/v2/finance/reads/evidence/list_versions?${params}`,
        {},
        options,
      ),
    );
    const version = result.versions.find(
      (row) =>
        row.version_id === binding.evidenceVersionId &&
        row.evidence_id === binding.evidenceId,
    );
    if (version) {
      if (version.media_object_id && UUID.test(version.media_object_id))
        return version.media_object_id;
      if (
        !version.media_object_id &&
        version.content_checksum === binding.originalChecksum &&
        binding.originalMediaId &&
        UUID.test(binding.originalMediaId)
      )
        return binding.originalMediaId;
      throw sourceUnavailable();
    }
    if (!result.next_cursor || seen.has(result.next_cursor)) break;
    cursor = result.next_cursor;
    seen.add(cursor);
  }
  throw sourceUnavailable();
}

export interface StatementTransaction {
  date: string;
  description: string;
  reference: string;
  amount: string;
  currency: string;
  source_page?: number;
}

export interface DocumentSuggestions {
  vendor_name?: string;
  vendor_reference?: string;
  vendor_invoice_date?: string;
  due_date?: string;
  currency?: string;
  declared_total?: string;
  memo?: string;
  line_items: DocumentLine[];
  statement: {
    account_reference?: string;
    period_start?: string;
    period_end?: string;
    opening_balance?: string;
    closing_balance?: string;
    transactions: StatementTransaction[];
  };
}

const record = (value: unknown): Record<string, unknown> =>
  value !== null && typeof value === "object" && !Array.isArray(value)
    ? (value as Record<string, unknown>)
    : {};
const string = (value: unknown): string | undefined =>
  typeof value === "string" && value.trim() ? value : undefined;
const MONEY = /^-?\d{1,24}(?:\.\d{1,4})?$/;
const money = (value: unknown): string | undefined =>
  typeof value === "string" && MONEY.test(value) ? value : undefined;

export function billLinesMatchTotal(
  lines: DocumentLine[],
  total: string,
): boolean {
  if (!MONEY.test(total)) return false;
  const scaled = (value: string) => {
    const [whole = "0", fraction = ""] = value.replace("-", "").split(".");
    const valueScaled =
      BigInt(whole) * 10000n + BigInt(fraction.padEnd(4, "0"));
    return value.startsWith("-") ? -valueScaled : valueScaled;
  };
  if (!lines.length) return scaled(total) > 0n;
  let sum = 0n;
  for (const line of lines) {
    if (
      !MONEY.test(line.quantity) ||
      !MONEY.test(line.unit_price) ||
      !line.description.trim()
    )
      return false;
    const product = scaled(line.quantity) * scaled(line.unit_price);
    if (scaled(line.quantity) <= 0n || scaled(line.unit_price) < 0n)
      return false;
    if (product % 10000n !== 0n) return false;
    sum += product / 10000n;
  }
  return sum > 0n && sum === scaled(total);
}

/** Never coerce model numbers into money. Ambiguous or malformed values
 * remain missing so the reviewer must resolve them from the source. */
export function documentSuggestions(value: unknown): DocumentSuggestions {
  const fields = record(value);
  const suggestions = record(fields.suggestions ?? fields);
  const statement = record(suggestions.statement);
  return {
    vendor_name: string(suggestions.vendor_name),
    vendor_reference: string(suggestions.vendor_reference),
    vendor_invoice_date: string(suggestions.vendor_invoice_date),
    due_date: string(suggestions.due_date),
    currency: string(suggestions.currency),
    declared_total: money(suggestions.declared_total),
    memo: string(suggestions.memo),
    line_items: (Array.isArray(suggestions.line_items)
      ? suggestions.line_items
      : []
    )
      .map(record)
      .map((line) => ({
        description: string(line.description) ?? "",
        quantity: money(line.quantity) ?? "",
        unit_price: money(line.unit_price) ?? "",
      })),
    statement: {
      account_reference: string(statement.account_reference),
      period_start: string(statement.period_start),
      period_end: string(statement.period_end),
      opening_balance: money(statement.opening_balance),
      closing_balance: money(statement.closing_balance),
      transactions: (Array.isArray(statement.transactions)
        ? statement.transactions
        : []
      )
        .map(record)
        .map((row) => ({
          date: string(row.date) ?? "",
          description: string(row.description) ?? "",
          reference: string(row.reference) ?? "",
          // Invalid amounts stay blank and block import; never drop a row.
          amount: money(row.amount) ?? "",
          currency: string(row.currency) ?? string(suggestions.currency) ?? "",
          source_page:
            typeof row.source_page === "number" ? row.source_page : undefined,
        })),
    },
  };
}

/** A human correction overlays suggestions while retaining the source text,
 * page data, and other extraction metadata for review on another device. */
export function reviewedDocumentFields(
  value: JsonValue | undefined,
  confirmed: JsonRecord,
): JsonRecord {
  const fields =
    value && typeof value === "object" && !Array.isArray(value) ? value : {};
  const suggestions = fields.suggestions;
  const prior =
    suggestions &&
    typeof suggestions === "object" &&
    !Array.isArray(suggestions)
      ? suggestions
      : fields;
  return { ...fields, suggestions: { ...prior, ...confirmed } };
}

export function extractionError(reason: unknown): string {
  if (reason instanceof ApiError) {
    if (reason.status === 404)
      return "This server does not expose document extraction, or the source is no longer available. Your uploaded document is saved. Update the server or reopen it from Documents.";
    if (reason.status === 401)
      return "Your session expired. Sign in again to continue; your document is saved.";
    if (reason.status === 403)
      return "Your role cannot extract this document. Ask a workspace administrator for access.";
    if (reason.status === 0)
      return "Connection lost. Your document is saved. Reconnect to check extraction progress.";
  }
  return reason instanceof Error
    ? reason.message
    : "Extraction could not finish. Your original document is saved.";
}

export const documentApi = {
  sourceMedia,
  start: async (
    evidenceId: string,
    assistWithAi: boolean,
    retryToken = "initial",
    options: CallOptions = {},
  ) => {
    const payload = {
      evidence_id: evidenceId,
      assist_with_ai: assistWithAi,
      retry: retryToken !== "initial",
    };
    const result = await financeV2Api.commandWithRecovery(
      "evidence.extract",
      payload,
      keyedByContent(
        "evidence.extract",
        { ...payload, retry: retryToken },
        "One reading per document; reading it again takes a new retry token.",
      ),
      options,
    );
    return result.receipt.result as {
      job_id: string;
      evidence_id: string;
      evidence_version_id: string;
    };
  },
  status: async (
    evidenceId: string,
    options: CallOptions = {},
  ): Promise<ExtractionJob | null> =>
    unwrapV2Read<ExtractionJob | null>(
      await requestJson(
        `/api/v2/finance/reads/evidence/extraction_status?evidence_id=${encodeURIComponent(evidenceId)}`,
        {},
        options,
      ),
    ),
  capabilities: (options: CallOptions = {}) =>
    requestJson<{
      available: boolean;
      pdf_text: boolean;
      image_ocr: boolean;
      pdf_ocr: boolean;
      ai_suggestions: boolean;
      limits: Record<string, number>;
    }>("/api/v1/media/extraction-capabilities", {}, options),
};

/** Explicit CSV mapping handed to the existing banking importer. Negative
 * amounts mean money out. Values stay strings throughout preview/import. */
export function statementCsv(rows: StatementTransaction[]): string {
  if (!rows.length) throw new Error("No transaction rows to import.");
  const cell = (value: string) => `"${value.replace(/"/g, '""')}"`;
  const records = rows.map((row, index) => {
    if (
      !/^\d{4}-\d{2}-\d{2}$/.test(row.date) ||
      !Number.isFinite(Date.parse(`${row.date}T00:00:00Z`)) ||
      new Date(`${row.date}T00:00:00Z`).toISOString().slice(0, 10) !==
        row.date ||
      !MONEY.test(row.amount) ||
      !/^[A-Z]{3}$/.test(row.currency)
    )
      throw new Error(
        `Check the date, signed amount, and currency on transaction ${index + 1}.`,
      );
    return [row.date, row.description, row.reference, row.amount, row.currency]
      .map(cell)
      .join(",");
  });
  return ["date,description,reference,amount,currency", ...records].join("\n");
}

export const statementCsvMapping = {
  encoding: "utf-8",
  delimiter: ",",
  has_header: true,
  date_format: "%Y-%m-%d",
  decimal_separator: ".",
  thousands_separator: null,
  columns: {
    booking_date: "date",
    description: "description",
    reference: "reference",
    amount: "amount",
    currency: "currency",
  },
  amount_mode: "SIGNED",
  sign_rule: { negative_is_debit: true },
  timezone: "UTC",
};

export interface StatementSource {
  digest: string;
  media?: MediaObject;
  evidenceId?: string;
}

/** Review is explicit before this call. A derived CSV is retained as
 * evidence for larger previews; its provenance names the original run. */
export async function importReviewedStatement(
  input: {
    evidenceId: string;
    runId: string;
    bankAccountId: string;
    bookId: string;
    rows: StatementTransaction[];
    prepared?: StatementSource;
    onPrepared?: (source: StatementSource) => void | Promise<void>;
  },
  options: CallOptions = {},
): Promise<string> {
  const csv = statementCsv(input.rows);
  const bytes = new TextEncoder().encode(csv);
  if (bytes.length > 4 * 1024 * 1024)
    throw new Error("This statement exceeds the 4 MiB banking import limit.");
  let source: { content: number[] } | { evidence_id: string };
  if (bytes.length <= 8192) {
    source = { content: Array.from(bytes) };
  } else {
    const digest = keyedByContent(
      "statement.review",
      {
        evidence: input.evidenceId,
        run: input.runId,
        book: input.bookId,
        csv,
      },
      "Never sent: it only tells whether the reviewed rows changed since the file was prepared.",
    );
    let prepared: StatementSource =
      input.prepared?.digest === digest ? input.prepared : { digest };
    const media =
      prepared.media ??
      (await rawUpload(
        {
          name: `reviewed-${input.evidenceId}.csv`,
          contentType: "text/csv",
          body: new Blob([csv], { type: "text/csv" }),
        },
        options,
      ));
    prepared = { ...prepared, media };
    await input.onPrepared?.(prepared);
    const payload = {
      document_type: "BANK_STATEMENT",
      origin_channel: "WEB",
      retention_class: "ACCOUNTING",
      source_media_object_id: media.id,
      source_bucket: media.bucket,
      source_object_key: media.object_key,
      checksum_sha256: media.checksum_sha256,
      size_bytes: media.size_bytes,
      book_id: input.bookId,
      version_media_object_id: media.id,
      encryption_status: "UNKNOWN",
      detail: {
        source_evidence_id: input.evidenceId,
        extraction_run_id: input.runId,
        human_reviewed: true,
      },
    };
    // Use the established command wrapper so source-owner defaults stay
    // consistent with canonical evidence registration.
    const registered = prepared.evidenceId
      ? null
      : await financeV2Api.commandWithRecovery(
          "evidence.register",
          payload,
          keyedByContent(
            "evidence.register",
            { media: media.id, source: input.evidenceId },
            "Names one uploaded file, and a file is registered once.",
          ),
          options,
        );
    const evidenceId =
      prepared.evidenceId ??
      (registered?.receipt.result as { evidence_id?: string } | null)
        ?.evidence_id;
    if (!evidenceId)
      throw new Error(
        "The reviewed CSV was saved but returned no evidence id.",
      );
    source = { evidence_id: evidenceId };
    await input.onPrepared?.({ ...prepared, evidenceId });
  }
  const stagePayload = {
    bank_account_id: input.bankAccountId,
    source_kind: "CSV",
    source_name: `reviewed-${input.evidenceId}.csv`,
    ...source,
    parser_name: "csv",
    parser_version: 1,
    mapping: {
      ...statementCsvMapping,
      source_evidence_id: input.evidenceId,
      extraction_run_id: input.runId,
    },
  };
  const identity = {
    evidence: input.evidenceId,
    run: input.runId,
    account: input.bankAccountId,
    csv,
  };
  const staged = await financeV2Api.commandWithRecovery(
    "banking.import.stage",
    stagePayload,
    keyedByContent(
      "banking.import.stage",
      identity,
      "The same reviewed statement into the same account is the same import.",
    ),
    options,
  );
  const importId = (staged.receipt.result as { import_id?: string } | null)
    ?.import_id;
  if (!importId)
    throw new Error(
      "The import returned no id. Reopen Banking to check its status.",
    );
  await financeV2Api.commandWithRecovery(
    "banking.import.parse",
    { import_id: importId },
    keyedByContent(
      "banking.import.parse",
      { importId },
      "Names one import, which is parsed once.",
    ),
    options,
  );
  await financeV2Api.commandWithRecovery(
    "banking.import.commit",
    { import_id: importId },
    keyedByContent(
      "banking.import.commit",
      { importId },
      "Names one import, which is committed once.",
    ),
    options,
  );
  return importId;
}
