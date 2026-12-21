/** Wire types for the admin API. Mirrors docs/admin/api-contract.md (v1). */

export interface Page<T> {
  items: T[];
  next_cursor: string | null;
}

export interface Me {
  subject: string;
  scopes: string[];
}

export interface CountSeriesPoint {
  date: string;
  count: number;
}

export interface MrrEntry {
  currency: string;
  /** Exact decimal string with four fractional digits. Never parse to a float. */
  amount: string;
}

/**
 * Chat and trigger runs grouped by what served them. `provider_id` and `model_id` are the
 * recorded effective values, the run's selector for older runs, or `"unknown"`. `"none"`
 * means no provider was configured; `"override"` means an engine test model served it.
 */
export interface UsageRow {
  provider_id: string;
  model_id: string;
  runs: number;
  /** The budgeted total; prompt and completion are its split. */
  tokens: number;
  prompt_tokens: number;
  completion_tokens: number;
}

/** Eval runs grouped on the provider and model recorded for each run. */
export interface EvalUsageRow {
  provider_id: string;
  model_id: string;
  runs: number;
  tokens: number;
}

/** Eval spend, kept apart from chat usage. */
export interface EvalUsage {
  runs: number;
  tokens: number;
  by_provider_model: EvalUsageRow[];
}

/** One ranked workspace in the overview's top-workspaces list. */
export interface TenantUsageRank {
  tenant_id: string;
  name: string;
  runs: number;
  tokens: number;
  eval_runs: number;
  eval_tokens: number;
}

export interface OverviewAi {
  /** Chat and trigger runs only; eval spend is `eval`. */
  runs: number;
  tokens: number;
  by_model: { model_id: string; runs: number; tokens: number }[];
  /** Newest active workspaces read for these figures (at most 200). */
  sampled_tenants: number;
  /** Sampled workspaces whose database errored or timed out, so are not counted. */
  skipped_tenants: number;
  /** True when more active workspaces exist than were sampled. */
  capped: boolean;
  /** Added with per-provider accounting; absent on older servers. */
  by_provider_model?: UsageRow[];
  eval?: EvalUsage;
  /** Top 10 sampled workspaces by chat plus eval tokens. */
  by_tenant?: TenantUsageRank[];
  by_tenant_scope?: "sampled";
}

export interface Overview {
  range_days: number;
  tenants: { total: number; active: number; suspended: number; new_in_range: number };
  users: { total: number; active: number; new_in_range: number };
  subscriptions: { trialing: number; active: number; past_due: number; canceled: number };
  mrr: MrrEntry[];
  ai: OverviewAi;
  series: { tenant_signups: CountSeriesPoint[]; user_signups: CountSeriesPoint[] };
}

export type WorkspaceUnavailableReason =
  | "workspace_provisioning"
  | "workspace_failed"
  | "workspace_unavailable";

/** `GET /tenants/{id}/ai-usage`: one workspace's AI usage over `range_days`. */
export interface TenantAiUsage {
  tenant_id: string;
  range_days: number;
  runs: number;
  tokens: number;
  prompt_tokens: number;
  completion_tokens: number;
  by_provider_model: UsageRow[];
  eval: EvalUsage;
  /** False when the workspace database cannot be read; every figure is then zero. */
  available: boolean;
  unavailable_reason: WorkspaceUnavailableReason | null;
}

export type TenantStatus = "ACTIVE" | "PROVISIONING" | "FAILED" | "SUSPENDED";
export type SubscriptionStatus = "TRIALING" | "ACTIVE" | "PAST_DUE" | "CANCELED";
export type LiveSubscriptionStatus = Exclude<SubscriptionStatus, "CANCELED">;

export interface TenantSubscriptionSummary {
  plan_code: string;
  plan_name: string;
  status: SubscriptionStatus;
}

export interface Tenant {
  id: string;
  name: string;
  tier: string;
  region: string;
  status: TenantStatus;
  created_at: string;
  member_count: number;
  subscription: TenantSubscriptionSummary | null;
}

export interface TenantMember {
  user_id: string;
  email: string;
  role: string;
  granted_scopes: string[];
}

export interface SubscriptionDetail {
  id: string;
  tenant_id: string;
  tenant_name: string;
  plan_id: string;
  plan_code: string;
  plan_name: string;
  price_id: string;
  currency: string;
  interval: PriceInterval;
  amount: string;
  status: SubscriptionStatus;
  trial_ends_at: string | null;
  current_period_start: string;
  current_period_end: string;
  cancel_at_period_end: boolean;
  canceled_at: string | null;
  created_at: string;
  updated_at: string;
}

export interface TenantDetail extends Omit<Tenant, "subscription"> {
  entity_status: string;
  members: TenantMember[];
  subscription: SubscriptionDetail | null;
}

export interface AdminUser {
  id: string;
  email: string;
  first_name: string;
  last_name: string;
  is_active: boolean;
  created_at: string;
  tenant_count: number;
}

export interface UserMembership {
  tenant_id: string;
  tenant_name: string;
  role: string;
  granted_scopes: string[];
}

export interface UserDetail extends AdminUser {
  memberships: UserMembership[];
}

export type PriceInterval = "MONTH" | "YEAR";
export type CatalogStatus = "ACTIVE" | "ARCHIVED";

export interface Price {
  id: string;
  plan_id: string;
  currency: string;
  interval: PriceInterval;
  amount: string;
  status: CatalogStatus;
  created_at: string;
}

export interface Plan {
  id: string;
  code: string;
  name: string;
  description: string;
  status: CatalogStatus;
  created_at: string;
  updated_at: string;
  prices: Price[];
}

/** `anthropic` is reserved by the contract for a native Messages-API path; no preset uses it yet. */
export type ProviderKind = "azure_openai" | "openai" | "anthropic" | "mock";

/** Which HTTP API the backend calls: OpenAI Responses, Chat Completions, or the Anthropic Messages API. */
export type WireApi = "chat_completions" | "responses" | "anthropic_messages";

/** What a provider can do. An unset flag keeps its default (tools, structured output and streaming on; vision and documents off). */
export interface ProviderCapabilities {
  tools?: boolean;
  structured_output?: boolean;
  vision?: boolean;
  documents?: boolean;
  streaming?: boolean;
}

export interface Provider {
  id: string;
  code: string;
  kind: ProviderKind;
  label: string;
  endpoint: string | null;
  deployment: string | null;
  api_version: string | null;
  model_ids: string[];
  /** Missing on rows written before the field existed; treat as `chat_completions`. */
  wire_api?: WireApi;
  /** Preset id the provider was created from. Informational only. */
  preset?: string | null;
  /** Longest answer one call may produce. `null` uses the platform default of 4096. */
  max_output_tokens?: number | null;
  context_window?: number | null;
  capabilities?: ProviderCapabilities;
  /** Credits charged per 1000 prompt tokens, an exact decimal string. `null` or absent: unpriced. */
  input_credits_per_1k?: string | null;
  /** Credits charged per 1000 completion tokens, an exact decimal string. */
  output_credits_per_1k?: string | null;
  /** Scales the whole charge. A decimal string above 0 and up to 1000. Absent means "1". */
  credit_multiplier?: string;
  enabled: boolean;
  is_default: boolean;
  has_secret: boolean;
  /** Last four characters of the stored key. The key itself is never returned. */
  secret_hint: string | null;
  created_at: string;
  updated_at: string;
}

export interface ProviderInput {
  code?: string;
  kind?: ProviderKind;
  label?: string;
  endpoint?: string | null;
  deployment?: string | null;
  api_version?: string | null;
  model_ids?: string[];
  wire_api?: WireApi;
  preset?: string | null;
  /** `null` on PATCH clears the limit. */
  max_output_tokens?: number | null;
  context_window?: number | null;
  capabilities?: ProviderCapabilities;
  /** Decimal strings, never numbers. `null` on PATCH clears a rate (the model becomes unpriced). */
  input_credits_per_1k?: string | null;
  output_credits_per_1k?: string | null;
  credit_multiplier?: string;
  /**
   * Not listed in the contract's mutation bodies, but `Provider.enabled` exists and the UI
   * needs a way to change it. Sent on PATCH; see the report for the open contract question.
   */
  enabled?: boolean;
  /** Write-only. Omit to keep the stored secret. */
  api_key?: string;
}

export type PresetKeyMode = "required" | "optional" | "none";

/** A one-click starting point from `GET /ai/presets` (static, identical for every caller). */
export interface Preset {
  id: string;
  label: string;
  description: string;
  kind: ProviderKind;
  /** `null` means the admin must enter one. */
  endpoint: string | null;
  endpoint_hint: string | null;
  wire_api: WireApi;
  wire_api_choices: WireApi[];
  api_key: PresetKeyMode;
  supports_discovery: boolean;
  docs_url: string;
  suggested_code: string;
}

export interface DiscoveredModel {
  id: string;
  label: string;
  owned_by: string | null;
  created: string | null;
}

/** Exactly one of `api_key` / `provider_id`, unless the endpoint needs no key. */
export interface DiscoverModelsInput {
  kind: ProviderKind;
  endpoint?: string;
  api_version?: string;
  api_key?: string;
  provider_id?: string;
}

export interface DiscoverModelsResult {
  models: DiscoveredModel[];
  host: string;
  /** True when the provider listed more models than the server returns (1000). */
  truncated: boolean;
}

export interface ProviderTestResult {
  ok: boolean;
  latency_ms: number;
  detail: string;
}

export interface AuditEntry {
  id: string;
  actor_id: string;
  action: string;
  target_type: string;
  target_id: string;
  payload: Record<string, unknown>;
  created_at: string;
}

export type CreditKind = "GRANT" | "DEBIT" | "REFUND" | "ADJUST" | "SIGNUP";

/** One line of a user's credit ledger. Amounts are exact decimal strings, signed. */
export interface CreditEntry {
  id: string;
  at: string;
  kind: CreditKind;
  amount: string;
  balance_after: string;
  run_id?: string | null;
  conversation_id?: string | null;
  purpose?: string | null;
  model_id?: string | null;
  prompt_tokens?: number | null;
  completion_tokens?: number | null;
  /** False for a debit whose model had no rates, so it cost nothing. */
  priced?: boolean | null;
  memo?: string | null;
}

/** `GET /users/{id}/credits`. */
export interface UserCredits {
  balance: string;
  unit?: string;
  /** False when runs are not blocked at a zero balance. */
  enforced?: boolean;
  recent: CreditEntry[];
  next_cursor?: string | null;
}

/** `POST /users/{id}/credits`. The server may answer with only the balance. */
export interface CreditAdjustInput {
  /** Signed decimal string. Positive grants, negative adjusts down. */
  amount: string;
  memo: string;
}

export interface AiUsageRow {
  day: string;
  provider_id?: string | null;
  /** Null when the ledger row recorded no model. */
  model_id: string | null;
  runs: number;
  prompt_tokens: number;
  completion_tokens: number;
  /** Exact decimal string. */
  credits: string;
}

export interface AiUsageTotals {
  runs?: number | null;
  prompt_tokens?: number | null;
  completion_tokens?: number | null;
  credits?: string | null;
}

/** `GET /ai-usage`. */
export interface AiUsage {
  items: AiUsageRow[];
  totals?: AiUsageTotals | null;
}

export interface ListParams {
  limit?: number;
  cursor?: string;
}

export type SettingKey = "relay" | "billing_service" | "web_search" | "mail_gateway";

/** A run-time setting. `value` is null while the server's environment applies. */
export interface PlatformSetting {
  key: SettingKey;
  value: Record<string, unknown> | null;
  takes_secret: boolean;
  has_secret: boolean;
  secret_hint: string | null;
  updated_at: string | null;
}

export interface SettingChange {
  value: Record<string, unknown>;
  secret?: string;
  clear_secret?: boolean;
}
