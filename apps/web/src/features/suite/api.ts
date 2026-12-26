//! Typed client for the usable-core endpoints (roadmap Phase 1).
//!
//! The generated `finance-v2.generated.ts` types are wrong for many of these
//! (wrapped `{spec}` inputs, lowercase enums), so each call here sends the FLAT,
//! UPPER_SNAKE payload the server decodes. Money stays a string end to end.
//! Contract: docs/finance-os/contracts/v1/usable-core-endpoints.md.

import {
  financeV2Api,
  requestJson,
  unwrapV2Read,
  type CallOptions,
  type ExecutionResult,
  type JsonRecord,
  type PayeeDetailsStored,
} from "@finops/api-client";

import { Refused } from "../../lib/attempt";
import { workspaceKeys } from "../../lib/query";

// ---------------------------------------------------------------------------
// plumbing
// ---------------------------------------------------------------------------

type Params = Record<string, string | number | boolean | null | undefined>;

function query(params: Params): string {
  const entries = Object.entries(params).filter(
    ([, v]) => v !== undefined && v !== null && v !== "",
  );
  if (entries.length === 0) return "";
  return `?${new URLSearchParams(entries.map(([k, v]) => [k, String(v)])).toString()}`;
}

function withBook(bookId: string | null | undefined, options: CallOptions): CallOptions {
  if (!bookId) return options;
  return { ...options, headers: { "x-book-id": bookId, ...options.headers } };
}

export interface Page<T> {
  items: T[];
  next_cursor: string | null;
}

export async function read<T>(
  domain: string,
  name: string,
  params: Params = {},
  options: CallOptions = {},
  bookId?: string | null,
): Promise<T> {
  return unwrapV2Read<T>(
    await requestJson<unknown>(
      `/api/v2/finance/reads/${domain}/${name}${query(params)}`,
      {},
      withBook(bookId, options),
    ),
  );
}

export async function readPage<T>(
  domain: string,
  name: string,
  params: Params = {},
  options: CallOptions = {},
  bookId?: string | null,
): Promise<Page<T>> {
  const page = await read<Partial<Page<T>>>(domain, name, params, options, bookId);
  return { items: page.items ?? [], next_cursor: page.next_cursor ?? null };
}

/** A fresh key per attempt. Used where the payload must NOT be hashed into the
 * key (secrets), and for deliberate "make another one" actions. Keep the same
 * key across retries of ONE attempt. */
export function newAttemptKey(prefix: string): string {
  return `${prefix}-${globalThis.crypto.randomUUID()}`;
}

export async function command(
  operation: string,
  payload: JsonRecord,
  key: string,
  options: CallOptions = {},
  bookId?: string | null,
): Promise<ExecutionResult> {
  return financeV2Api.commandWithRecovery(operation, payload, key, withBook(bookId, options));
}

/** The verdict a command's receipt records. A command can answer HTTP 200 with
 * a DENIED or FAILED state, so success is only ever `SUCCEEDED`. */
export function succeeded(result: ExecutionResult | null | undefined): boolean {
  return result?.receipt?.state === "SUCCEEDED";
}

export function failureMessage(result: ExecutionResult | null | undefined): string {
  const receipt = result?.receipt;
  return (
    receipt?.error_reason ??
    receipt?.error_code ??
    "The change did not complete. Nothing was recorded, so it is safe to try again."
  );
}

/** The `result` object a command recorded. */
export function resultOf(result: ExecutionResult): Record<string, unknown> {
  const value = result.receipt?.result;
  return value && typeof value === "object" && !Array.isArray(value)
    ? (value as Record<string, unknown>)
    : {};
}

/** Query keys: tenant-scoped like every other workspace cache entry. */
export const suiteKeys = {
  root: () => [...workspaceKeys.tenant(), "suite"] as const,
  parties: (role?: string, q?: string) =>
    [...suiteKeys.root(), "parties", role ?? "any", q ?? ""] as const,
  party: (id: string) => [...suiteKeys.root(), "party", id] as const,
  paymentTerms: () => [...suiteKeys.root(), "payment-terms"] as const,
  beneficiaries: (partyId: string) => [...suiteKeys.root(), "beneficiaries", partyId] as const,
  bankAccounts: () => [...suiteKeys.root(), "bank-accounts"] as const,
  headers: (params: Params) => [...suiteKeys.root(), "headers", params] as const,
  members: () => [...suiteKeys.root(), "members"] as const,
  inviteLinks: () => [...suiteKeys.root(), "invite-links"] as const,
  closeDefinitions: (bookId: string) => [...suiteKeys.root(), "close-definitions", bookId] as const,
  periods: (bookId: string) => [...suiteKeys.root(), "periods", bookId] as const,
  items: (q?: string) => [...suiteKeys.root(), "items", q ?? ""] as const,
  catalog: (q?: string) => [...suiteKeys.root(), "catalog", q ?? ""] as const,
  projects: (q?: string) => [...suiteKeys.root(), "projects", q ?? ""] as const,
};

// ---------------------------------------------------------------------------
// parties and payees
// ---------------------------------------------------------------------------

export interface PartySummary {
  party_id: string;
  display_name: string;
  party_kind: string;
  status: string;
  external_ref: string | null;
  roles: string[];
  email: string | null;
  phone: string | null;
  tax_id: string | null;
  row_version: number;
  sort_key: string;
}

export function searchParties(
  params: {
    q?: string;
    role?: "CUSTOMER" | "VENDOR" | "PAYEE";
    status?: string;
    limit?: number;
    cursor?: string;
  },
  options: CallOptions = {},
): Promise<Page<PartySummary>> {
  return readPage<PartySummary>("commercial", "search_parties", params, options);
}

export interface Beneficiary {
  beneficiary_id: string;
  party_id: string;
  label: string;
  currency: string;
  /** Masked: the server never returns the account number. */
  account_display: string;
  /** Whether a bank file can pay it: usable details are stored behind it. */
  details_stored?: PayeeDetailsStored["details_stored"];
  status: string;
  current_revision: number;
  row_version: number;
}

export async function listBeneficiaries(
  partyId: string,
  options: CallOptions = {},
): Promise<Beneficiary[]> {
  const page = await read<{ items: Beneficiary[] }>(
    "commercial",
    "list_beneficiaries",
    { party_id: partyId, status: "ACTIVE" },
    options,
  );
  return page.items ?? [];
}

// ---- the full party record (roadmap Phase 4, spec party-item-data) ----------

export type AddressKind = "REGISTERED" | "BILLING" | "SHIPPING" | "REMIT_TO" | "OTHER";
export type ChannelKind = "EMAIL" | "PHONE" | "OTHER";
export type PartyRole = "CUSTOMER" | "VENDOR" | "PAYEE";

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
  channel: ChannelKind;
  channel_value: string;
  is_primary: boolean;
  verified: boolean;
}

export interface PartyTaxIdentity {
  tax_identity_id: string;
  jurisdiction: string;
  identity_type: string;
  identity_value: string;
  valid_from: string | null;
  valid_to: string | null;
  /** Only for a valid Indian GSTIN: the state and PAN it carries. */
  state_code?: string;
  state_name?: string | null;
  pan?: string;
  /** Present for GSTINs; false when the stored value fails the checksum. */
  checksum_valid?: boolean;
}

/** Why a party looks like another: `tax_id`, `name` or `email`. */
export type DuplicateReason = "tax_id" | "name" | "email";

export interface PartyDuplicate {
  party_id: string;
  display_name: string;
  status: "ACTIVE" | "INACTIVE";
  reasons: DuplicateReason[];
  email: string | null;
  tax_id: string | null;
  row_version: number;
}

export type TaxTreatment = "REGISTERED" | "UNREGISTERED" | "COMPOSITION" | "SEZ" | "OVERSEAS";

/** A thing to check on the record. A warning never blocks a save. */
export interface PartyWarning {
  code: "state_mismatch" | "missing_gstin" | string;
  message: string;
  address_id: string | null;
}

export interface PaymentTerms {
  payment_terms_id: string;
  code: string;
  label: string;
  due_days: number;
  discount_percent?: string | null;
  discount_days?: number | null;
}

export interface PartyRecord {
  party_id: string;
  display_name: string;
  party_kind: "ORGANIZATION" | "PERSON";
  status: "ACTIVE" | "INACTIVE";
  external_ref: string | null;
  notes: string;
  row_version: number;
  roles: PartyRole[];
  default_payment_terms_id: string | null;
  default_payment_terms: PaymentTerms | null;
  /** Exact decimal text with four fractional digits, or null. */
  credit_limit: string | null;
  default_currency: string | null;
  tax_treatment: TaxTreatment | null;
  warnings: PartyWarning[];
  /** Other live parties that share a tax number, name or email with this one. */
  duplicates: PartyDuplicate[];
  /** Set when this party was merged into another; it is inactive and read-only. */
  merged_into: { party_id: string; display_name: string } | null;
  merged_from: Array<{ party_id: string; display_name: string; merged_at: string }>;
  addresses: PartyAddress[];
  channels: PartyChannel[];
  tax_identities: PartyTaxIdentity[];
}

export function getParty(partyId: string, options: CallOptions = {}): Promise<PartyRecord> {
  return read<PartyRecord>("commercial", "get_party", { party_id: partyId }, options);
}

export async function listPaymentTerms(options: CallOptions = {}): Promise<PaymentTerms[]> {
  const page = await read<{ items: PaymentTerms[] }>(
    "commercial",
    "list_payment_terms",
    {},
    options,
  );
  return page.items ?? [];
}

/** One address in a party update. Pass `address_id` to change an existing
 * address in place; leave it out to add a new one. */
export interface AddressChange {
  address_id?: string;
  address_key: string;
  address_kind: AddressKind;
  line1: string;
  line2?: string | null;
  city?: string | null;
  region?: string | null;
  postal_code?: string | null;
  country_code: string;
  is_primary: boolean;
}

export interface ChannelChange {
  channel_id?: string;
  channel_key: string;
  channel: ChannelKind;
  channel_value: string;
  is_primary: boolean;
}

export interface TaxIdentityChange {
  jurisdiction: string;
  identity_type: string;
  identity_value: string;
  valid_from?: string | null;
  valid_to?: string | null;
}

export interface PartyPatch {
  display_name?: string;
  notes?: string;
  status?: "ACTIVE" | "INACTIVE";
  default_payment_terms_id?: string;
  /** Exact decimal text, 0 or more, at most four fractional digits. */
  credit_limit?: string;
  default_currency?: string;
  tax_treatment?: TaxTreatment;
  /** Fields to empty. Setting and clearing the same field in one update is refused. */
  clear_fields?: Array<
    "credit_limit" | "default_currency" | "tax_treatment" | "default_payment_terms" | "notes"
  >;
  remove_address_ids?: string[];
  remove_channel_ids?: string[];
  remove_tax_identities?: Array<{ jurisdiction: string; identity_type: string }>;
  /** Save even though another party holds the same tax number. */
  acknowledge_duplicates?: boolean;
  open_roles?: PartyRole[];
  close_roles?: PartyRole[];
  addresses?: AddressChange[];
  channels?: ChannelChange[];
  tax_identities?: TaxIdentityChange[];
}

/** `commercial.party.update`, gated by the party's `row_version`. `attemptKey`
 * is one random key per submit: a retry of the same attempt reuses it, so the
 * server replays the first outcome instead of applying the change twice. */
export async function updateParty(
  party: Pick<PartyRecord, "party_id" | "row_version">,
  patch: PartyPatch,
  attemptKey: string,
  options: CallOptions = {},
): Promise<ExecutionResult> {
  const payload: JsonRecord = {
    party_id: party.party_id,
    expected_version: party.row_version,
    open_roles: patch.open_roles ?? [],
    close_roles: patch.close_roles ?? [],
    addresses: (patch.addresses ?? []) as unknown as JsonRecord[],
    channels: (patch.channels ?? []) as unknown as JsonRecord[],
    tax_identities: (patch.tax_identities ?? []) as unknown as JsonRecord[],
  };
  if (patch.display_name !== undefined) payload.display_name = patch.display_name;
  if (patch.notes !== undefined) payload.notes = patch.notes;
  if (patch.status !== undefined) payload.status = patch.status;
  if (patch.default_payment_terms_id !== undefined)
    payload.default_payment_terms_id = patch.default_payment_terms_id;
  if (patch.credit_limit !== undefined) payload.credit_limit = patch.credit_limit;
  if (patch.default_currency !== undefined) payload.default_currency = patch.default_currency;
  if (patch.tax_treatment !== undefined) payload.tax_treatment = patch.tax_treatment;
  if (patch.clear_fields?.length) payload.clear_fields = patch.clear_fields;
  if (patch.remove_address_ids?.length) payload.remove_address_ids = patch.remove_address_ids;
  if (patch.remove_channel_ids?.length) payload.remove_channel_ids = patch.remove_channel_ids;
  if (patch.remove_tax_identities?.length)
    payload.remove_tax_identities = patch.remove_tax_identities as unknown as JsonRecord[];
  if (patch.acknowledge_duplicates) payload.acknowledge_duplicates = true;
  const result = await command("commercial.party.update", payload, attemptKey, options);
  if (!succeeded(result)) throw new Refused(failureMessage(result));
  return result;
}

/** Parties that look like the one being typed (spec 3.3). Used before saving. */
export async function findPartyDuplicates(
  params: { name?: string; email?: string; tax_id?: string; exclude_party_id?: string },
  options: CallOptions = {},
): Promise<PartyDuplicate[]> {
  const page = await read<{ items: PartyDuplicate[] }>(
    "commercial",
    "find_party_duplicates",
    params,
    options,
  );
  return page.items ?? [];
}

/** `commercial.party.merge`: keep `target`, fold `source` into it. History and
 * posted documents are not rewritten; the source id resolves to the target. */
export async function mergeParties(
  source: Pick<PartyRecord, "party_id" | "row_version">,
  target: Pick<PartyRecord, "party_id" | "row_version">,
  attemptKey: string,
  options: CallOptions = {},
): Promise<ExecutionResult> {
  const payload: JsonRecord = {
    source_party_id: source.party_id,
    target_party_id: target.party_id,
    expected_source_version: source.row_version,
    expected_target_version: target.row_version,
  };
  const result = await command("commercial.party.merge", payload, attemptKey, options);
  if (!succeeded(result)) throw new Refused(failureMessage(result));
  return result;
}

// ---- bulk import and edit (spec party-item-data 4.x) -----------------------

export type ImportAction = "create" | "update" | "duplicate" | "invalid";

/** The server's verdict on one CSV row. Nothing is written by a preview. */
export interface ImportPreviewItem {
  row: number;
  name: string;
  action: ImportAction;
  /** The party an `update` or `duplicate` row matched. */
  party_id: string | null;
  row_version: number | null;
  matched_name: string | null;
  /** Fields an `update` would change. Empty means the row is already up to date. */
  changes: string[];
  /** Why a row is `invalid` or `duplicate`, one sentence each. */
  errors: string[];
  warnings: string[];
}

export interface ImportPreview {
  items: ImportPreviewItem[];
  counts: Record<ImportAction, number>;
}

/** What the commit sends for one row: the file's cells plus the preview's decision. */
export type ImportCommitRow = Record<string, unknown> & {
  row: number;
  action: "create" | "update";
  party_id?: string;
  expected_version?: number;
};

/** `reads/commercial/preview_party_import`: a read that takes the parsed rows in a
 * POST body (they do not fit a query string). It runs in a read-only transaction. */
export async function previewPartyImport(
  rows: readonly object[],
  options: CallOptions = {},
): Promise<ImportPreview> {
  return unwrapV2Read<ImportPreview>(
    await requestJson<unknown>(
      "/api/v2/finance/reads/commercial/preview_party_import",
      { method: "POST", body: JSON.stringify({ rows }) },
      options,
    ),
  );
}

export interface ImportResult {
  created: number;
  updated: number;
  unchanged: number;
}

/** `commercial.party.import_rows`: every row in one transaction, so the file is
 * imported whole or not at all. One attempt key per confirm; a retry reuses it. */
export async function importParties(
  rows: readonly ImportCommitRow[],
  attemptKey: string,
  options: CallOptions = {},
): Promise<ImportResult> {
  const payload: JsonRecord = { rows: rows as unknown as JsonRecord[] };
  const result = await command("commercial.party.import_rows", payload, attemptKey, options);
  if (!succeeded(result)) throw new Refused(failureMessage(result));
  const out = resultOf(result);
  return {
    created: Number(out.created ?? 0),
    updated: Number(out.updated ?? 0),
    unchanged: Number(out.unchanged ?? 0),
  };
}

export interface BulkPatch {
  status?: "ACTIVE" | "INACTIVE";
  add_roles?: PartyRole[];
  remove_roles?: PartyRole[];
  default_payment_terms_id?: string;
  default_currency?: string;
  tax_treatment?: TaxTreatment;
}

export interface BulkResult {
  updated: string[];
  skipped: Array<{ party_id: string; reason: string }>;
}

/** `commercial.party.bulk_update`: one patch for many parties. A party whose
 * version moved is skipped and reported; the rest still apply. */
export async function bulkUpdateParties(
  parties: ReadonlyArray<{ party_id: string; row_version: number }>,
  patch: BulkPatch,
  attemptKey: string,
  options: CallOptions = {},
): Promise<BulkResult> {
  const payload: JsonRecord = {
    parties: parties.map((p) => ({ party_id: p.party_id, expected_version: p.row_version })),
    ...(patch as unknown as JsonRecord),
  };
  const result = await command("commercial.party.bulk_update", payload, attemptKey, options);
  if (!succeeded(result)) throw new Refused(failureMessage(result));
  const out = resultOf(result);
  return {
    updated: (out.updated as string[] | undefined) ?? [],
    skipped: (out.skipped as BulkResult["skipped"] | undefined) ?? [],
  };
}

// ---- the item master (spec party-item-data 5.x) -----------------------------

export interface CatalogItem {
  catalog_item_id: string;
  sku: string;
  label: string;
  description: string;
  item_kind: "GOOD" | "SERVICE";
  uom_code: string | null;
  status: "ACTIVE" | "INACTIVE";
  row_version: number;
  /** 4, 6 or 8 digits, or null. */
  hsn_sac: string | null;
  /** A lowercase slug the tax packs' determination rules read, or null. */
  tax_category: string | null;
  /** The linked stock item, if any. */
  inv_item_id: string | null;
  stock_name: string | null;
  /** Current base-list prices, one per currency, as exact decimal text. */
  prices: Array<{ currency: string; unit_price: string }>;
}

export function listCatalogItems(
  params: { q?: string; status?: string; kind?: string; limit?: number; cursor?: string },
  options: CallOptions = {},
): Promise<Page<CatalogItem>> {
  return readPage<CatalogItem>("commercial", "list_catalog_items", params, options);
}

export interface CatalogItemInput {
  sku: string;
  label: string;
  description: string;
  item_kind: "GOOD" | "SERVICE";
  /** Unit code such as EA or KG. It is created when it does not exist. */
  uom_code?: string;
  /** Empty string clears; undefined leaves the stored value. */
  hsn_sac?: string;
  tax_category?: string;
  price?: { currency: string; unit_price: string };
}

/** `commercial.catalog.upsert`: keyed by SKU. Returns the item's id and version. */
export async function upsertCatalogItem(
  input: CatalogItemInput,
  attemptKey: string,
  options: CallOptions = {},
): Promise<{ catalog_item_id: string; row_version: number }> {
  const today = new Date().toISOString().slice(0, 10);
  const payload: JsonRecord = {
    sku: input.sku,
    label: input.label,
    description: input.description,
    item_kind: input.item_kind,
    uom: input.uom_code
      ? { code: input.uom_code, label: input.uom_code, dimension: "COUNT", base_ratio: null }
      : null,
    price: input.price
      ? {
          price_list: "BASE",
          currency: input.price.currency,
          unit_price: input.price.unit_price,
          valid_from: today,
          valid_to: null,
        }
      : null,
    ...(input.hsn_sac !== undefined ? { hsn_sac: input.hsn_sac } : {}),
    ...(input.tax_category !== undefined ? { tax_category: input.tax_category } : {}),
  };
  const result = await command("commercial.catalog.upsert", payload, attemptKey, options);
  if (!succeeded(result)) throw new Refused(failureMessage(result));
  const out = resultOf(result);
  return {
    catalog_item_id: String(out.catalog_item_id ?? ""),
    row_version: Number(out.row_version ?? 0),
  };
}

/** `commercial.catalog.link_stock`: link a catalog item to a stock item, or pass
 * null to unlink. The stock item's SKU must equal the catalog SKU. */
export async function linkStockItem(
  input: { catalog_item_id: string; inv_item_id: string | null; expected_version: number },
  attemptKey: string,
  options: CallOptions = {},
): Promise<void> {
  const payload: JsonRecord = { ...input };
  const result = await command("commercial.catalog.link_stock", payload, attemptKey, options);
  if (!succeeded(result)) throw new Refused(failureMessage(result));
}

/** `commercial.terms.upsert`: terms are keyed by code. */
export async function upsertPaymentTerms(
  input: { code: string; label: string; due_days: number },
  attemptKey: string,
  options: CallOptions = {},
): Promise<PaymentTerms> {
  const payload: JsonRecord = { ...input, discount_percent: null, discount_days: null };
  const result = await command("commercial.terms.upsert", payload, attemptKey, options);
  if (!succeeded(result)) throw new Refused(failureMessage(result));
  const out = resultOf(result);
  return {
    payment_terms_id: String(out.payment_terms_id ?? ""),
    code: input.code,
    label: input.label,
    due_days: input.due_days,
  };
}

export interface BankDetailsInput {
  account_number: string;
  routing_code?: string;
  account_holder?: string;
}

/** `commercial.bank_detail.store`. The account number is sent once, here, and
 * is never echoed back: the result is only a reference and a masked display.
 * Pass the SAME `attemptKey` when retrying one attempt (it is random, never a
 * hash of the number). */
export async function storeBankDetail(
  input: BankDetailsInput,
  attemptKey: string,
  options: CallOptions = {},
): Promise<{ secret_ref: string; account_display: string }> {
  const payload: JsonRecord = { account_number: input.account_number };
  if (input.routing_code) payload.routing_code = input.routing_code;
  if (input.account_holder) payload.account_holder = input.account_holder;
  const result = await command("commercial.bank_detail.store", payload, attemptKey, options);
  if (!succeeded(result)) throw new Refused(failureMessage(result));
  const out = resultOf(result);
  return {
    secret_ref: String(out.secret_ref ?? ""),
    account_display: String(out.account_display ?? ""),
  };
}

/** `commercial.beneficiary.register` with the reference from the vault. */
export async function registerBeneficiary(
  input: {
    party_id: string;
    label: string;
    currency: string;
    account_display: string;
    secret_ref: string;
  },
  key: string,
  options: CallOptions = {},
): Promise<Beneficiary & { adopted: boolean }> {
  const payload: JsonRecord = { ...input };
  const result = await command("commercial.beneficiary.register", payload, key, options);
  if (!succeeded(result)) throw new Refused(failureMessage(result));
  const out = resultOf(result);
  return {
    beneficiary_id: String(out.beneficiary_id ?? ""),
    party_id: input.party_id,
    label: input.label,
    currency: input.currency,
    account_display: input.account_display,
    // The server keeps a payee only with the details just stored behind it.
    details_stored: true,
    status: String(out.status ?? "ACTIVE"),
    current_revision: Number(out.revision ?? 1),
    row_version: 1,
    adopted: out.adopted === true,
  };
}

// ---------------------------------------------------------------------------
// bank accounts
// ---------------------------------------------------------------------------

export interface BankAccount {
  bank_account_id: string;
  account_key: string;
  display_name: string;
  institution: string | null;
  currency: string;
  external_ref_masked: string;
  connector: string;
  posting_role: string;
  ledger_account_id: string | null;
  clearing_account_id?: string | null;
  status: string;
  row_version: number;
  /** Whether our own number is stored for payment files. Never the number. */
  bank_details_stored?: boolean;
}

export async function listBankAccounts(options: CallOptions = {}): Promise<BankAccount[]> {
  const page = await read<{ items: BankAccount[] }>("banking", "list_accounts", {}, options);
  return page.items ?? [];
}

export async function openBankAccount(
  input: {
    display_name: string;
    institution?: string;
    currency: string;
    /** Masked reference such as "****1234" (never the full number). */
    external_ref_masked: string;
    connector: "CSV" | "OFX" | "QFX" | "MT940" | "CAMT053" | "MANUAL";
    ledger_account_id?: string | null;
  },
  key: string,
  options: CallOptions = {},
): Promise<{ bank_account_id: string }> {
  const accountKey = `${input.display_name}`
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .slice(0, 100);
  const payload: JsonRecord = {
    account_key: accountKey || "account",
    display_name: input.display_name,
    currency: input.currency,
    external_ref_masked: input.external_ref_masked,
    connector: input.connector,
    posting_role: "LEDGER",
  };
  if (input.institution) payload.institution = input.institution;
  if (input.ledger_account_id) payload.ledger_account_id = input.ledger_account_id;
  const result = await command("banking.account.open", payload, key, options);
  if (!succeeded(result)) throw new Refused(failureMessage(result));
  return { bank_account_id: String(resultOf(result).bank_account_id ?? "") };
}

// ---------------------------------------------------------------------------
// accounts, items, projects, documents
// ---------------------------------------------------------------------------

export interface AccountOption {
  id: string;
  account_number: string;
  account_name: string;
  account_type: string;
  is_active: boolean;
}

export function searchAccounts(
  params: { q?: string; account_type?: string; limit?: number },
  options: CallOptions = {},
  bookId?: string | null,
): Promise<Page<AccountOption>> {
  return readPage<AccountOption>("core", "search_accounts", params, options, bookId);
}

export interface StockItem {
  item_id: string;
  sku: string;
  name: string;
  base_uom: string;
  lifecycle: string;
  qty_on_hand: string;
  qty_reserved: string;
  stock_value: string;
}

export function listStockItems(
  params: { q?: string; limit?: number; cursor?: string },
  options: CallOptions = {},
): Promise<Page<StockItem>> {
  return readPage<StockItem>("inventory", "list_items", params, options);
}

export interface ProjectRow {
  project_id: string;
  code: string;
  name: string;
  customer_name: string | null;
  currency: string;
  lifecycle: string;
  start_date: string | null;
  end_date: string | null;
}

export function listProjects(
  params: { q?: string; lifecycle?: string; limit?: number; cursor?: string },
  options: CallOptions = {},
): Promise<Page<ProjectRow>> {
  return readPage<ProjectRow>("projects", "list_projects", params, options);
}

export interface HeaderRow {
  header_id: string;
  document_kind: string;
  status: string;
  document_number: string | null;
  temporary_ref: string;
  party_id: string | null;
  party_name: string | null;
  currency: string;
  issue_date: string | null;
  due_date: string | null;
  gross_total: string;
  /** Drafts have zero header totals until issue; this is the lines' sum. */
  lines_gross_total: string;
  memo: string;
  created_at: string;
  /** Needed by commands that edit or discard the draft. */
  row_version: number;
}

export function listHeaders(
  params: {
    kind?: string;
    status?: string;
    party_id?: string;
    q?: string;
    limit?: number;
    cursor?: string;
  },
  options: CallOptions = {},
): Promise<Page<HeaderRow>> {
  return readPage<HeaderRow>("commercial", "list_headers", params, options);
}

// ---------------------------------------------------------------------------
// close: checklist, reopen, next fiscal year
// ---------------------------------------------------------------------------

/** A starter checklist the owner can edit before activating. */
export interface ChecklistCheck {
  check_key: string;
  kind:
    | "AR_AP_CONTROL_TIE_OUT"
    | "BANK_RECONCILIATION"
    | "INVENTORY_GL_TIE_OUT"
    | "SUSPENSE_REVIEW"
    | "SCHEDULED_POSTINGS"
    | "INTERCOMPANY_BALANCE"
    | "CONTROL_FINDINGS"
    | "OPEN_WORK_ITEMS";
  level: "HARD" | "SOFT";
  label: string;
}

export const STARTER_CHECKLIST: readonly ChecklistCheck[] = [
  {
    check_key: "ar-ap-tie-out",
    kind: "AR_AP_CONTROL_TIE_OUT",
    level: "HARD",
    label: "Invoices and bills agree with the ledger",
  },
  {
    check_key: "suspense-review",
    kind: "SUSPENSE_REVIEW",
    level: "HARD",
    label: "Nothing is left in suspense",
  },
  {
    check_key: "scheduled-postings",
    kind: "SCHEDULED_POSTINGS",
    level: "SOFT",
    label: "Scheduled postings are up to date",
  },
  {
    check_key: "open-work",
    kind: "OPEN_WORK_ITEMS",
    level: "SOFT",
    label: "No review items are waiting",
  },
  {
    check_key: "control-findings",
    kind: "CONTROL_FINDINGS",
    level: "SOFT",
    label: "No unresolved control findings",
  },
];

/** `close.definition.create` + `close.definition.activate`. Needs the book. */
export async function createAndActivateChecklist(
  bookId: string,
  input: { name: string; checks: readonly ChecklistCheck[]; requiredSignoffs: number },
  key: string,
  options: CallOptions = {},
): Promise<void> {
  const payload: JsonRecord = {
    code: "month-end",
    name: input.name,
    owner: "Finance",
    required_signoffs: input.requiredSignoffs,
    exception_policy: { waive_soft: true },
    activate: true,
    checks: input.checks.map((c) => ({
      check_key: c.check_key,
      kind: c.kind,
      level: c.level,
      params: {},
      evidence_required: false,
      waivable: c.level === "SOFT",
    })),
  };
  const result = await command("close.definition.create", payload, key, options, bookId);
  if (!succeeded(result)) throw new Refused(failureMessage(result));
}

export interface ReopenRequest {
  approval_id: string;
  approval_state: string;
  expected_version: number;
  reason: string;
  expires_at: string | null;
  deduplicated: boolean;
}

/** `close.period.request_reopen`. */
export async function requestReopen(
  bookId: string,
  input: { fiscal_period_id: string; reason: string; request_nonce?: number },
  key: string,
  options: CallOptions = {},
): Promise<ReopenRequest> {
  const payload: JsonRecord = {
    fiscal_period_id: input.fiscal_period_id,
    reason: input.reason,
    request_nonce: input.request_nonce ?? 1,
  };
  const result = await command("close.period.request_reopen", payload, key, options, bookId);
  if (!succeeded(result)) throw new Refused(failureMessage(result));
  const out = resultOf(result);
  return {
    approval_id: String(out.approval_id ?? ""),
    approval_state: String(out.approval_state ?? ""),
    expected_version: Number(out.expected_version ?? 0),
    reason: String(out.reason ?? input.reason),
    expires_at: out.expires_at ? String(out.expires_at) : null,
    deduplicated: out.deduplicated === true,
  };
}

/** `workflow.approval.decide`. */
export async function decideApproval(
  approvalId: string,
  decision: "APPROVE" | "REJECT",
  reason: string | null,
  key: string,
  options: CallOptions = {},
): Promise<string> {
  const payload: JsonRecord = { approval_id: approvalId, decision, reason };
  const result = await command("workflow.approval.decide", payload, key, options);
  if (!succeeded(result)) throw new Refused(failureMessage(result));
  return String(resultOf(result).state ?? "");
}

/** `close.period.reopen` with the approval from [`requestReopen`]. The reason
 * and expected_version must be the ones the request returned, unchanged. */
export async function reopenPeriod(
  bookId: string,
  input: {
    fiscal_period_id: string;
    reason: string;
    expected_version: number;
    approval_id: string;
  },
  key: string,
  options: CallOptions = {},
): Promise<void> {
  const payload: JsonRecord = { ...input };
  const result = await command("close.period.reopen", payload, key, options, bookId);
  if (!succeeded(result)) throw new Refused(failureMessage(result));
}

/** `close.fiscal_year.open`: the next year, starting where the latest ends. */
export async function openNextFiscalYear(
  bookId: string,
  expectedStartDate: string,
  key: string,
  options: CallOptions = {},
): Promise<{ code: string; start_date: string; end_date: string }> {
  const payload: JsonRecord = { expected_start_date: expectedStartDate };
  const result = await command("close.fiscal_year.open", payload, key, options, bookId);
  if (!succeeded(result)) throw new Refused(failureMessage(result));
  const out = resultOf(result);
  return {
    code: String(out.code ?? ""),
    start_date: String(out.start_date ?? ""),
    end_date: String(out.end_date ?? ""),
  };
}

// ---------------------------------------------------------------------------
// team access (plain authenticated routes, not commands)
// ---------------------------------------------------------------------------

export interface Member {
  membership_id: string;
  user_id: string;
  role: string;
  /** A role the workspace defined, held in place of `role`. */
  custom_role_id?: string | null;
  custom_role_name?: string | null;
  granted_scopes: string[];
  version: number;
  label: string | null;
  is_you: boolean;
  /** The accounting firm the person is here through, when they are. */
  firm_id?: string | null;
  firm_name?: string | null;
  created_at: string;
}

export interface InviteLink {
  id: string;
  role: string;
  custom_role_id?: string | null;
  note: string | null;
  status: "PENDING" | "ACCEPTED" | "REVOKED" | "EXPIRED";
  created_at: string;
  expires_at: string;
  accepted_at: string | null;
}

const IDENTITY = "/api/v2/finance/identity";

export async function listMembers(options: CallOptions = {}): Promise<Member[]> {
  const data = unwrapV2Read<{ items: Member[] }>(
    await requestJson<unknown>(`${IDENTITY}/members`, {}, options),
  );
  return data.items ?? [];
}

export async function listInviteLinks(
  options: CallOptions = {},
): Promise<{ items: InviteLink[]; invitable_roles: string[] }> {
  const data = unwrapV2Read<{ items?: InviteLink[]; invitable_roles?: string[] }>(
    await requestJson<unknown>(`${IDENTITY}/invite-links`, {}, options),
  );
  return { items: data.items ?? [], invitable_roles: data.invitable_roles ?? [] };
}

function post(path: string, body: unknown, options: CallOptions = {}) {
  return requestJson<unknown>(
    path,
    { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(body) },
    options,
  );
}

/** Returns the one-time token; the caller builds the join URL from it. */
export async function createInviteLink(
  input: { role: string; note?: string; ttl_hours?: number },
  options: CallOptions = {},
): Promise<{ link: InviteLink; token: string }> {
  return unwrapV2Read(await post(`${IDENTITY}/invite-links`, input, options));
}

export async function revokeInviteLink(id: string, options: CallOptions = {}): Promise<void> {
  await post(`${IDENTITY}/invite-links/${id}/revoke`, {}, options);
}

export async function changeMemberRole(
  membershipId: string,
  input: { expected_version: number; role: string },
  options: CallOptions = {},
): Promise<void> {
  await post(`${IDENTITY}/members/${membershipId}/role`, input, options);
}

export async function endMember(
  membershipId: string,
  expectedVersion: number,
  options: CallOptions = {},
): Promise<void> {
  await post(
    `${IDENTITY}/members/${membershipId}/end`,
    { expected_version: expectedVersion },
    options,
  );
}

/** The existing accept route. The caller must already be signed in. */
export async function acceptInvitation(
  token: string,
  options: CallOptions = {},
): Promise<{ id: string; name: string; status: string }> {
  return requestJson(
    `/auth/invitations/${encodeURIComponent(token)}/accept`,
    { method: "POST" },
    options,
  );
}

/** The link an owner shares. */
export function joinUrl(token: string, origin: string = globalThis.location?.origin ?? ""): string {
  return `${origin}/app/join?token=${encodeURIComponent(token)}`;
}
