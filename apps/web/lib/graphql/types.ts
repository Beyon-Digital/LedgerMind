/**
 * GraphQL_Client — typed GraphQL data models and the money codec.
 *
 * This module declares the TypeScript shapes for every spec-3 GraphQL operation
 * the Web_App consumes, and the **money codec** that deserializes monetary
 * fields. The two load-bearing invariants:
 *
 * 1. Every monetary field is a {@link MonetaryString} (a branded exact-decimal
 *    string), never a JavaScript `number` (Requirements 1.5, 1.6).
 * 2. The money codec retains each monetary value **verbatim as a string** and
 *    NEVER routes it through `Number()` / `parseFloat()` (Requirement 1.6). A
 *    value's decimal validity is (re)checked at render time by the money cell,
 *    so an invalid value surfaces a non-blocking error marker rather than a
 *    numeric approximation (Requirement 2.5).
 *
 * The actual urql `Client` wiring (auth / tenant / epoch exchanges) lives in
 * `lib/graphql/client.ts` (task 4.2); the typed operation functions that use
 * these models live in `lib/graphql/operations.ts`.
 */

import type { MonetaryString } from "../money/decimal";

export type { MonetaryString } from "../money/decimal";

// ---------------------------------------------------------------------------
// Query / mutation result models (spec-3 contract; monetary fields = string)
// ---------------------------------------------------------------------------

/** A single chart-of-accounts balance row from `getAccountBalances`. */
export interface AccountBalance {
  accountId: string;
  accountNumber: string;
  accountName: string;
  /** Exact-decimal balance; never a JS number (Req 1.6). */
  balance: MonetaryString;
}

/** A single raw transaction ledger row from `getTransactionLedger`. */
export interface LedgerEntry {
  id: string;
  /** ISO-8601 posting timestamp. */
  postedAt: string;
  description: string;
  /** Exact-decimal debit amount; never a JS number (Req 1.6). */
  debits: MonetaryString;
  /** Exact-decimal credit amount; never a JS number (Req 1.6). */
  credits: MonetaryString;
}

/** The paged result envelope returned by `getTransactionLedger`. */
export interface LedgerResult {
  totalCount: number;
  entries: LedgerEntry[];
}

/** The short-lived authorized document URL from `getPrivateDocumentUrl`. */
export interface SecureUrlResult {
  documentId: string;
  authorizedUrl: string;
  /** ISO-8601 expiry of the SAS URL. */
  expiresAt: string;
}

/** The outcome of `bookManualJournalEntry`. */
export interface TransactionStatus {
  success: boolean;
  aggregateVersion: number;
  errorDetails: string | null;
}

/** The outcome of `overrideAiReconciliation`. */
export interface ReconciliationStatus {
  success: boolean;
  /** ISO-8601 reconciliation timestamp. */
  reconciledAt: string;
}

// ---------------------------------------------------------------------------
// Mutation input models (monetary fields = string)
// ---------------------------------------------------------------------------

/** One line of a manual journal entry. */
export interface JournalLineInput {
  accountNumber: string;
  /** Exact-decimal debit amount transmitted verbatim; never a float (Req 8.4). */
  debitAmount: MonetaryString;
  /** Exact-decimal credit amount transmitted verbatim; never a float (Req 8.4). */
  creditAmount: MonetaryString;
}

/** The full manual journal entry submitted to `bookManualJournalEntry`. */
export interface JournalEntryInput {
  description: string;
  /** ISO-8601 value date. */
  valueDate: string;
  lines: JournalLineInput[];
}

/** The fields submitted to `overrideAiReconciliation`. */
export interface ReconciliationOverrideInput {
  bankTransactionId: string;
  matchedSystemEntityId: string;
  overrideReason: string;
}

// ---------------------------------------------------------------------------
// Result type — the typed outcome of every operation
// ---------------------------------------------------------------------------

/**
 * The classification of a failed operation. `authentication` (a `401`-class
 * Authentication_Error) drives the unauthenticated state (Req 1.3);
 * `authorization` (a `403`-class Authorization_Error) drives an inline
 * access-denied state retaining the view (Req 1.4); `network`/`graphql` are
 * generic transport/server failures the view surfaces as retryable errors.
 */
export type ResultErrorKind =
  | "authentication"
  | "authorization"
  | "network"
  | "graphql";

/** A failed operation outcome. */
export interface ResultError {
  ok: false;
  kind: ResultErrorKind;
  message: string;
}

/** A successful operation outcome carrying the typed, money-as-string data. */
export interface ResultOk<T> {
  ok: true;
  data: T;
}

/**
 * The discriminated outcome of a typed GraphQL operation: either `data` on
 * success or a classified error. Views switch on `result.ok`.
 */
export type Result<T> = ResultOk<T> | ResultError;

// ---------------------------------------------------------------------------
// Money codec — string-only, never Number()/parseFloat (Req 1.6)
// ---------------------------------------------------------------------------

/**
 * Deserialize a single monetary field from a GraphQL response.
 *
 * Money crosses the wire as a GraphQL `String`, so the codec retains the value
 * **verbatim** as a branded {@link MonetaryString}. It NEVER calls `Number()`
 * or `parseFloat()` — doing so would risk silent IEEE-754 precision loss across
 * the `NUMERIC(28,4)` domain (Req 1.6). Decimal validity is intentionally NOT
 * enforced here: an invalid value is carried through unchanged and flagged at
 * render time by the money cell as a non-blocking error marker (Req 2.5).
 *
 * A non-string value violates the API contract; rather than coercing it through
 * a number, the codec yields a non-decimal marker (the empty string, which
 * `isMonetaryString` rejects) so the offending cell renders the error marker.
 */
export function decodeMonetary(raw: unknown): MonetaryString {
  if (typeof raw === "string") {
    return raw as MonetaryString;
  }
  return "" as MonetaryString;
}

/** Read a `string` field, defaulting to `""` for a missing/non-string value. */
function decodeString(raw: unknown): string {
  return typeof raw === "string" ? raw : "";
}

/** Read a `number` field, defaulting to `0` for a missing/non-number value. */
function decodeNumber(raw: unknown): number {
  return typeof raw === "number" && Number.isFinite(raw) ? raw : 0;
}

/** Decode one raw `AccountBalance` node, keeping `balance` as a string. */
export function decodeAccountBalance(raw: unknown): AccountBalance {
  const node = (raw ?? {}) as Record<string, unknown>;
  return {
    accountId: decodeString(node.accountId),
    accountNumber: decodeString(node.accountNumber),
    accountName: decodeString(node.accountName),
    balance: decodeMonetary(node.balance),
  };
}

/** Decode one raw `LedgerEntry` node, keeping `debits`/`credits` as strings. */
export function decodeLedgerEntry(raw: unknown): LedgerEntry {
  const node = (raw ?? {}) as Record<string, unknown>;
  return {
    id: decodeString(node.id),
    postedAt: decodeString(node.postedAt),
    description: decodeString(node.description),
    debits: decodeMonetary(node.debits),
    credits: decodeMonetary(node.credits),
  };
}

/** Decode a raw `LedgerResult`, decoding each entry through the money codec. */
export function decodeLedgerResult(raw: unknown): LedgerResult {
  const node = (raw ?? {}) as Record<string, unknown>;
  const rawEntries = Array.isArray(node.entries) ? node.entries : [];
  return {
    totalCount: decodeNumber(node.totalCount),
    entries: rawEntries.map(decodeLedgerEntry),
  };
}

/** Decode a raw `SecureUrlResult` (no monetary fields). */
export function decodeSecureUrlResult(raw: unknown): SecureUrlResult {
  const node = (raw ?? {}) as Record<string, unknown>;
  return {
    documentId: decodeString(node.documentId),
    authorizedUrl: decodeString(node.authorizedUrl),
    expiresAt: decodeString(node.expiresAt),
  };
}

/** Decode a raw `TransactionStatus`. */
export function decodeTransactionStatus(raw: unknown): TransactionStatus {
  const node = (raw ?? {}) as Record<string, unknown>;
  return {
    success: node.success === true,
    aggregateVersion: decodeNumber(node.aggregateVersion),
    errorDetails:
      typeof node.errorDetails === "string" ? node.errorDetails : null,
  };
}

/** Decode a raw `ReconciliationStatus`. */
export function decodeReconciliationStatus(raw: unknown): ReconciliationStatus {
  const node = (raw ?? {}) as Record<string, unknown>;
  return {
    success: node.success === true,
    reconciledAt: decodeString(node.reconciledAt),
  };
}

// ---------------------------------------------------------------------------
// Copilot reconciliation (advisory proposal + gate outcomes)
// ---------------------------------------------------------------------------

/** One candidate system entity scored against a bank line. */
export interface ReconciliationCandidateInput {
  systemEntityId: string;
  description: string;
}

/** Input for `copilotProposeReconciliation`. */
export interface CopilotProposeReconciliationInput {
  bankTransactionId: string;
  bankTransaction: string;
  candidates: ReconciliationCandidateInput[];
  proposedAmount: string | null;
}

/** An advisory bank↔system match returned by `copilotProposeReconciliation`. */
export interface ReconciliationProposal {
  id: string;
  bankTransactionId: string;
  matchedSystemEntityId: string;
  /** Advisory confidence score as a string — never a number. */
  matchConfidence: string;
  proposedAmount: string | null;
  outcome: string;
}

/** Decode a raw `ReconciliationProposalType`. */
export function decodeReconciliationProposal(raw: unknown): ReconciliationProposal {
  const node = (raw ?? {}) as Record<string, unknown>;
  return {
    id: decodeString(node.id),
    bankTransactionId: decodeString(node.bankTransactionId),
    matchedSystemEntityId: decodeString(node.matchedSystemEntityId),
    matchConfidence: decodeString(node.matchConfidence),
    proposedAmount:
      typeof node.proposedAmount === "string" ? node.proposedAmount : null,
    outcome: decodeString(node.outcome),
  };
}
