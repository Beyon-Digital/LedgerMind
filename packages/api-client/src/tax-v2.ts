import { financeV2Api, unwrapV2Read } from "./finance-v2";
import type { JsonRecord, JsonValue } from "./finance-v2";
import { requestJson } from "./http";
import type { CallOptions } from "./http";

/** Taxpayer kind is independent of the signed-in user's access role. */
export type TaxEntityKind =
  | "PERSONAL"
  | "SOLE_PROPRIETOR"
  | "COMPANY"
  | "PARTNERSHIP"
  | "NONPROFIT";

export interface TaxRuleComponent {
  name: string;
  /** Exact decimal percentage string; never a JavaScript number. */
  rate: string;
  account_number: string;
  compound?: boolean;
}

export interface TaxRuleDefinition {
  code: string;
  name: string;
  jurisdiction: string;
  inclusive: boolean;
  components: TaxRuleComponent[];
  effective_from?: string | null;
  effective_to?: string | null;
}

export interface TaxProfileCode extends TaxRuleDefinition {
  id: string | null;
  is_active: boolean;
  pack_id?: string;
  pack_version?: string;
  registration_id?: string;
}

export interface TaxEngine {
  plugin_id: string;
  plugin_version: string;
  name: string;
  jurisdiction: string;
  tax_category: "TRANSACTION_TAX" | "CUSTOM_PERCENTAGE";
  readiness: "REVIEW_REQUIRED" | "UNSUPPORTED" | "CUSTOM_RULES_REQUIRED";
  reason: string;
  approximate: boolean;
  code_count: number;
  source_refs: string[];
}

export interface TaxCatalogQuery {
  country: string;
  entity_kind: TaxEntityKind;
  /** Explicit YYYY-MM-DD makes catalog resolution reproducible. */
  as_of: string;
}

export interface TaxCatalog extends TaxCatalogQuery {
  entity_kinds: TaxEntityKind[];
  engines: TaxEngine[];
  filing_available: false;
  income_tax_available: false;
  can_configure: boolean;
}

export interface SaveTaxProfileInput {
  country: string;
  entity_kind: TaxEntityKind;
  period_start: string;
  period_end: string;
  jurisdiction?: string | null;
  plugin_id?: string | null;
  plugin_version?: string | null;
  /** 0 for initial setup, then the last server-returned revision. */
  expected_version: number;
  source_refs?: string[];
  /** Only accepted for custom-rules@1; at least one source ref is required. */
  custom_codes?: TaxRuleDefinition[];
}

export interface TaxProfile {
  entity_id: string;
  version: number;
  country: string;
  entity_kind: TaxEntityKind;
  period_start: string;
  period_end: string;
  jurisdiction: string;
  plugin_id: string | null;
  plugin_version: string | null;
  calculator_version: string;
  status: "DRAFT";
  readiness: "NEEDS_RULES" | "REVIEW_REQUIRED";
  source_refs: string[];
  codes: TaxProfileCode[];
  snapshot_digest: string;
  created_at: string;
  created_by: string;
}

export interface TaxPreviewQuery {
  profile_version: number;
  code: string;
  amount: string;
  document_date: string;
  mode?: "EXCLUSIVE" | "INCLUSIVE";
}

export interface TaxPreviewResult {
  entity_id: string;
  profile_version: number;
  snapshot_digest: string;
  plugin_id: string | null;
  plugin_version: string | null;
  calculator_version: string;
  document_date: string;
  status: "DRAFT";
  requires_review: true;
  source_refs: string[];
  calculation: {
    code: string;
    mode: "EXCLUSIVE" | "INCLUSIVE";
    base_amount: string;
    tax_amount: string;
    gross_amount: string;
    components: Array<{
      name: string;
      rate: string;
      account_number: string;
      tax_amount: string;
    }>;
  };
}

function query(params: Record<string, string | number | undefined>): string {
  const search = new URLSearchParams();
  for (const [key, value] of Object.entries(params)) {
    if (value !== undefined) search.set(key, String(value));
  }
  const encoded = search.toString();
  return encoded ? `?${encoded}` : "";
}

async function read<T>(path: string, options: CallOptions): Promise<T> {
  return unwrapV2Read<T>(await requestJson<JsonValue>(path, {}, options));
}

/** Canonical entity-scoped setup and exact draft preview. These methods never
 * post a journal, activate a tax registration, or submit a tax return. */
export const taxV2Api = {
  catalog: (params: TaxCatalogQuery, options: CallOptions = {}) =>
    read<TaxCatalog>(
      `/api/v2/finance/reads/tax/catalog${query({ ...params })}`,
      options,
    ),

  profile: async (options: CallOptions = {}): Promise<TaxProfile | null> =>
    (
      await read<{ profile: TaxProfile | null }>(
        "/api/v2/finance/reads/tax/profile",
        options,
      )
    ).profile,

  profileRevision: async (
    version: number,
    options: CallOptions = {},
  ): Promise<TaxProfile | null> =>
    (
      await read<{ profile: TaxProfile | null }>(
        `/api/v2/finance/reads/tax/profile${query({ version })}`,
        options,
      )
    ).profile,

  saveProfile: (
    input: SaveTaxProfileInput,
    idempotencyKey: string,
    options: CallOptions = {},
  ) =>
    financeV2Api.commandWithRecovery(
      "tax.profile.save",
      input as unknown as JsonRecord,
      idempotencyKey,
      options,
    ),

  preview: (params: TaxPreviewQuery, options: CallOptions = {}) =>
    read<TaxPreviewResult>(
      `/api/v2/finance/reads/tax/preview${query({ ...params })}`,
      options,
    ),
};
