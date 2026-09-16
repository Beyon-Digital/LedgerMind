/**
 * GraphQL_Client — typed operation surface.
 *
 * Each function wraps one spec-3 GraphQL operation as a typed call that takes a
 * urql {@link Client}, issues the query/mutation, and returns a {@link Result}
 * whose monetary fields are decoded as {@link MonetaryString}s (never numbers,
 * Req 1.5/1.6) via the `types.ts` money codec.
 *
 * The bearer-token attachment, `tenantId` injection, and epoch guard are
 * supplied by the urql exchanges configured in `lib/graphql/client.ts`
 * (task 4.2). These operation functions are agnostic to that wiring: they only
 * execute the document and classify the outcome. The `401`/`403` classification
 * here lets each view distinguish an Authentication_Error (Req 1.3) from an
 * Authorization_Error (Req 1.4).
 */

import { gql, type Client, type CombinedError } from "urql";

import {
  decodeAccountBalance,
  decodeLedgerResult,
  decodeReconciliationStatus,
  decodeSecureUrlResult,
  decodeReconciliationProposal,
  decodeTransactionStatus,
  type AccountBalance,
  type JournalEntryInput,
  type LedgerResult,
  type ReconciliationOverrideInput,
  type ReconciliationStatus,
  type Result,
  type ResultError,
  type SecureUrlResult,
  type TransactionStatus,
} from "./types";

// ---------------------------------------------------------------------------
// Operation documents
// ---------------------------------------------------------------------------
//
// Queries that scope to a tenant declare a `$tenantId` argument; the tenant
// exchange (task 4.2) supplies the Active_Tenant_Context as its value (Req
// 1.2/5.5). Every monetary field is selected as the GraphQL `String` it is and
// decoded verbatim — the documents never request a numeric money field.

export const GET_ACCOUNT_BALANCES = gql`
  query GetAccountBalances($tenantId: ID!) {
    getAccountBalances(tenantId: $tenantId) {
      accountId
      accountNumber
      accountName
      balance
    }
  }
`;

export const GET_TRANSACTION_LEDGER = gql`
  query GetTransactionLedger($tenantId: ID!, $limit: Int!, $offset: Int!) {
    getTransactionLedger(tenantId: $tenantId, limit: $limit, offset: $offset) {
      totalCount
      entries {
        id
        postedAt
        description
        debits
        credits
      }
    }
  }
`;

export const GET_PRIVATE_DOCUMENT_URL = gql`
  query GetPrivateDocumentUrl($tenantId: ID!, $documentId: ID!) {
    getPrivateDocumentUrl(tenantId: $tenantId, documentId: $documentId) {
      documentId
      authorizedUrl
      expiresAt
    }
  }
`;

export const BOOK_MANUAL_JOURNAL_ENTRY = gql`
  mutation BookManualJournalEntry($tenantId: ID!, $input: JournalEntryInput!) {
    bookManualJournalEntry(tenantId: $tenantId, input: $input) {
      success
      aggregateVersion
      errorDetails
    }
  }
`;

export const OVERRIDE_AI_RECONCILIATION = gql`
  mutation OverrideAiReconciliation(
    $tenantId: ID!
    $bankTransactionId: ID!
    $matchedSystemEntityId: ID!
    $overrideReason: String!
  ) {
    overrideAiReconciliation(
      tenantId: $tenantId
      bankTransactionId: $bankTransactionId
      matchedSystemEntityId: $matchedSystemEntityId
      overrideReason: $overrideReason
    ) {
      success
      reconciledAt
    }
  }
`;

// ---------------------------------------------------------------------------
// Operation variable shapes (the tenantId is injected by the client exchange)
// ---------------------------------------------------------------------------

/** `getAccountBalances` needs no caller variables; tenant is injected. */
export type GetAccountBalancesVars = Record<string, never>;
export interface GetTransactionLedgerVars {
  limit: number;
  offset: number;
}
export interface GetPrivateDocumentUrlVars {
  documentId: string;
}
export interface BookManualJournalEntryVars {
  input: JournalEntryInput;
}
export type OverrideAiReconciliationVars = ReconciliationOverrideInput;

// ---------------------------------------------------------------------------
// Error classification
// ---------------------------------------------------------------------------

/**
 * Read the HTTP status code off a urql {@link CombinedError}'s response, if any.
 * urql attaches the `fetch` `Response` to `error.response` for network-tier
 * failures, which is how a `401`/`403` surfaces to the client.
 */
function statusOf(error: CombinedError): number | undefined {
  const response = (error as { response?: { status?: number } }).response;
  return typeof response?.status === "number" ? response.status : undefined;
}

/** Collect the upper-cased `extensions.code` of every GraphQL error. */
function errorCodes(error: CombinedError): string[] {
  return error.graphQLErrors.map((gqlError) => {
    const code = (gqlError.extensions as { code?: unknown } | undefined)?.code;
    return typeof code === "string" ? code.toUpperCase() : "";
  });
}

/**
 * Classify a urql {@link CombinedError} into a {@link ResultError}. A `401`
 * status or an `UNAUTHENTICATED` code is an Authentication_Error (Req 1.3); a
 * `403` status or a `FORBIDDEN` code is an Authorization_Error (Req 1.4);
 * anything else is a network or generic GraphQL failure.
 */
export function classifyError(error: CombinedError): ResultError {
  const status = statusOf(error);
  const codes = errorCodes(error);

  if (status === 401 || codes.includes("UNAUTHENTICATED")) {
    return { ok: false, kind: "authentication", message: error.message };
  }
  if (status === 403 || codes.includes("FORBIDDEN")) {
    return { ok: false, kind: "authorization", message: error.message };
  }
  if (error.networkError) {
    return { ok: false, kind: "network", message: error.message };
  }
  return { ok: false, kind: "graphql", message: error.message };
}

// ---------------------------------------------------------------------------
// Typed operations
// ---------------------------------------------------------------------------

/**
 * `getAccountBalances` — chart-of-accounts balances for the active tenant. Each
 * `balance` is decoded verbatim as a {@link MonetaryString} (Req 1.6).
 */
export async function getAccountBalances(
  client: Client,
  vars: GetAccountBalancesVars = {} as GetAccountBalancesVars,
): Promise<Result<AccountBalance[]>> {
  const result = await client
    .query<{ getAccountBalances?: unknown[] }>(GET_ACCOUNT_BALANCES, { ...vars })
    .toPromise();

  if (result.error) {
    return classifyError(result.error);
  }
  const raw = Array.isArray(result.data?.getAccountBalances)
    ? result.data.getAccountBalances
    : [];
  return { ok: true, data: raw.map(decodeAccountBalance) };
}

/**
 * `getTransactionLedger` — one page of the raw ledger. `debits`/`credits` are
 * decoded verbatim as {@link MonetaryString}s (Req 1.6).
 */
export async function getTransactionLedger(
  client: Client,
  vars: GetTransactionLedgerVars,
): Promise<Result<LedgerResult>> {
  const result = await client
    .query<{ getTransactionLedger?: unknown }>(GET_TRANSACTION_LEDGER, {
      limit: vars.limit,
      offset: vars.offset,
    })
    .toPromise();

  if (result.error) {
    return classifyError(result.error);
  }
  return { ok: true, data: decodeLedgerResult(result.data?.getTransactionLedger) };
}

/**
 * `getPrivateDocumentUrl` — a short-lived SAS URL for a private document scoped
 * to the active tenant (Req 11.1).
 */
export async function getPrivateDocumentUrl(
  client: Client,
  vars: GetPrivateDocumentUrlVars,
): Promise<Result<SecureUrlResult>> {
  const result = await client
    .query<{ getPrivateDocumentUrl?: unknown }>(GET_PRIVATE_DOCUMENT_URL, {
      documentId: vars.documentId,
    })
    .toPromise();

  if (result.error) {
    return classifyError(result.error);
  }
  return {
    ok: true,
    data: decodeSecureUrlResult(result.data?.getPrivateDocumentUrl),
  };
}

/**
 * `bookManualJournalEntry` — post a balanced manual journal entry. Each line's
 * `debitAmount`/`creditAmount` is transmitted as its exact {@link MonetaryString}
 * verbatim; the codec never converts money through a float (Req 8.4).
 */
export async function bookManualJournalEntry(
  client: Client,
  vars: BookManualJournalEntryVars,
): Promise<Result<TransactionStatus>> {
  const result = await client
    .mutation<{ bookManualJournalEntry?: unknown }>(BOOK_MANUAL_JOURNAL_ENTRY, {
      input: vars.input,
    })
    .toPromise();

  if (result.error) {
    return classifyError(result.error);
  }
  return {
    ok: true,
    data: decodeTransactionStatus(result.data?.bookManualJournalEntry),
  };
}

/**
 * `overrideAiReconciliation` — override an AI reconciliation decision with a
 * stated reason (Req 9.3).
 */
export async function overrideAiReconciliation(
  client: Client,
  vars: OverrideAiReconciliationVars,
): Promise<Result<ReconciliationStatus>> {
  const result = await client
    .mutation<{ overrideAiReconciliation?: unknown }>(OVERRIDE_AI_RECONCILIATION, {
      bankTransactionId: vars.bankTransactionId,
      matchedSystemEntityId: vars.matchedSystemEntityId,
      overrideReason: vars.overrideReason,
    })
    .toPromise();

  if (result.error) {
    return classifyError(result.error);
  }
  return {
    ok: true,
    data: decodeReconciliationStatus(result.data?.overrideAiReconciliation),
  };
}

// ---------------------------------------------------------------------------
// Copilot reconciliation capability
// ---------------------------------------------------------------------------

export const COPILOT_PROPOSE_RECONCILIATION = gql`
  mutation CopilotProposeReconciliation($tenantId: ID!, $input: CopilotProposeReconciliationInput!) {
    copilotProposeReconciliation(tenantId: $tenantId, input: $input) {
      id
      bankTransactionId
      matchedSystemEntityId
      matchConfidence
      proposedAmount
      outcome
    }
  }
`;

export const COPILOT_ACCEPT_RECONCILIATION = gql`
  mutation CopilotAcceptReconciliation($tenantId: ID!, $proposalId: UUID!, $overrideReason: String!) {
    copilotAcceptReconciliation(tenantId: $tenantId, proposalId: $proposalId, overrideReason: $overrideReason) {
      success
      reconciledAt
    }
  }
`;

export const COPILOT_REJECT_RECONCILIATION = gql`
  mutation CopilotRejectReconciliation($tenantId: ID!, $proposalId: UUID!) {
    copilotRejectReconciliation(tenantId: $tenantId, proposalId: $proposalId) {
      id
      outcome
    }
  }
`;

/** Variables for {@link proposeReconciliation}. */
export interface ProposeReconciliationVars {
  input: {
    bankTransactionId: string;
    bankTransaction: string;
    candidates: { systemEntityId: string; description: string }[];
    proposedAmount: string | null;
  };
}

/**
 * `copilotProposeReconciliation` — produce an advisory match proposal. Money,
 * when carried, rides as a Monetary_String; the confidence in the response is
 * an advisory score rendered as a string (never a float).
 */
export async function proposeReconciliation(
  client: Client,
  vars: ProposeReconciliationVars,
): Promise<Result<import("./types").ReconciliationProposal>> {
  const result = await client
    .mutation<{ copilotProposeReconciliation?: unknown }>(
      COPILOT_PROPOSE_RECONCILIATION,
      { input: vars.input },
    )
    .toPromise();

  if (result.error) {
    return classifyError(result.error);
  }
  return {
    ok: true,
    data: decodeReconciliationProposal(result.data?.copilotProposeReconciliation),
  };
}

/** Variables for {@link acceptReconciliation}. */
export interface AcceptReconciliationVars {
  proposalId: string;
  overrideReason: string;
}

/**
 * `copilotAcceptReconciliation` — enact a proposal through the single gate
 * (`invoice:approve` enforced server-side); returns the reconciliation status.
 */
export async function acceptReconciliation(
  client: Client,
  vars: AcceptReconciliationVars,
): Promise<Result<ReconciliationStatus>> {
  const result = await client
    .mutation<{ copilotAcceptReconciliation?: unknown }>(
      COPILOT_ACCEPT_RECONCILIATION,
      { proposalId: vars.proposalId, overrideReason: vars.overrideReason },
    )
    .toPromise();

  if (result.error) {
    return classifyError(result.error);
  }
  return {
    ok: true,
    data: decodeReconciliationStatus(result.data?.copilotAcceptReconciliation),
  };
}

/** Variables for {@link rejectReconciliation}. */
export interface RejectReconciliationVars {
  proposalId: string;
}

/** `copilotRejectReconciliation` — record a rejection with no submission. */
export async function rejectReconciliation(
  client: Client,
  vars: RejectReconciliationVars,
): Promise<Result<{ id: string; outcome: string }>> {
  const result = await client
    .mutation<{
      copilotRejectReconciliation?: { id?: unknown; outcome?: unknown };
    }>(COPILOT_REJECT_RECONCILIATION, { proposalId: vars.proposalId })
    .toPromise();

  if (result.error) {
    return classifyError(result.error);
  }
  return {
    ok: true,
    data: {
      id:
        typeof result.data?.copilotRejectReconciliation?.id === "string"
          ? result.data.copilotRejectReconciliation.id
          : "",
      outcome:
        typeof result.data?.copilotRejectReconciliation?.outcome === "string"
          ? result.data.copilotRejectReconciliation.outcome
          : "",
    },
  };
}
