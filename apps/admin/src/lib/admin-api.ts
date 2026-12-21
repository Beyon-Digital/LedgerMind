import { ApiError, apiFetch, requestJson } from "@finops/api-client";

import type {
  AdminUser,
  AiUsage,
  AuditEntry,
  CreditAdjustInput,
  DiscoverModelsInput,
  DiscoverModelsResult,
  ListParams,
  LiveSubscriptionStatus,
  Me,
  Overview,
  Page,
  Plan,
  PlatformSetting,
  Preset,
  Price,
  PriceInterval,
  Provider,
  ProviderInput,
  ProviderTestResult,
  SettingChange,
  SubscriptionDetail,
  SubscriptionStatus,
  Tenant,
  TenantAiUsage,
  TenantDetail,
  TenantStatus,
  UserCredits,
  UserDetail,
} from "./types";

/**
 * Typed client for `/api/v2/admin/*` (docs/admin/api-contract.md).
 *
 * Transport, bearer header and error typing come from `@finops/api-client`. Errors are
 * `ApiError` instances; use `errorMessage` to show the contract's `error.message`.
 */

const BASE = "/api/v2/admin";

type Query = Record<string, string | number | boolean | undefined | null>;

function withQuery(path: string, query: Query = {}): string {
  const params = new URLSearchParams();
  for (const [key, value] of Object.entries(query)) {
    if (value === undefined || value === null || value === "") continue;
    params.set(key, String(value));
  }
  const text = params.toString();
  return `${BASE}${path}${text ? `?${text}` : ""}`;
}

interface Call {
  signal?: AbortSignal;
}

function get<T>(path: string, query?: Query, call: Call = {}): Promise<T> {
  return requestJson<T>(withQuery(path, query), { method: "GET" }, call);
}

function send<T>(method: string, path: string, body?: unknown): Promise<T> {
  return requestJson<T>(withQuery(path), {
    method,
    ...(body === undefined ? {} : { body: JSON.stringify(body) }),
  });
}

/** The server error message without the status suffix the shared client appends. */
export function errorMessage(error: unknown): string {
  if (error instanceof ApiError) {
    // Only a transport failure (status 0) means the API could not be reached. The shared
    // client files any HTTP status it has no named kind for (422, 413, 415...) under
    // "network" too, and those carry the server's own reason, which must be shown.
    if (error.kind === "network" && error.status === 0) {
      return "The admin API is unreachable. Check your connection and try again.";
    }
    return (
      error.message.replace(/ \(\d{3}\)\.?$/, "").trim() || `Request failed (${error.status}).`
    );
  }
  return error instanceof Error ? error.message : "Something went wrong.";
}

export function isStatus(error: unknown, status: number): boolean {
  return error instanceof ApiError && error.status === status;
}

export interface TenantFilters extends ListParams {
  search?: string;
  status?: TenantStatus | "";
}
export interface UserFilters extends ListParams {
  search?: string;
  is_active?: boolean | "";
}
export interface SubscriptionFilters extends ListParams {
  status?: SubscriptionStatus | "";
  tenant_id?: string;
}
export interface AuditFilters extends ListParams {
  actor?: string;
  action?: string;
}

export interface AiUsageFilters {
  /** YYYY-MM-DD, inclusive. */
  from: string;
  to: string;
  model_id?: string;
  user_id?: string;
  limit?: number;
}

export interface PlanInput {
  code: string;
  name: string;
  description: string;
}
export interface PriceInput {
  currency: string;
  interval: PriceInterval;
  /** Decimal string, validated by `validatePriceAmount`. Never a number. */
  amount: string;
}
export interface SubscriptionInput {
  plan_id: string;
  price_id: string;
  status: LiveSubscriptionStatus;
  trial_ends_at?: string;
}

export const adminApi = {
  me: (call?: Call) => get<Me>("/me", undefined, call),

  overview: (days: number, call?: Call) => get<Overview>("/metrics/overview", { days }, call),

  tenants: (filters: TenantFilters, call?: Call) =>
    get<Page<Tenant>>("/tenants", { ...filters }, call),
  tenant: (id: string, call?: Call) =>
    get<TenantDetail>(`/tenants/${encodeURIComponent(id)}`, undefined, call),
  tenantAiUsage: (id: string, days: number, call?: Call) =>
    get<TenantAiUsage>(`/tenants/${encodeURIComponent(id)}/ai-usage`, { days }, call),
  suspendTenant: (id: string, reason: string) =>
    send<TenantDetail>("POST", `/tenants/${encodeURIComponent(id)}/suspend`, { reason }),
  reactivateTenant: (id: string, reason: string) =>
    send<TenantDetail>("POST", `/tenants/${encodeURIComponent(id)}/reactivate`, { reason }),

  users: (filters: UserFilters, call?: Call) =>
    get<Page<AdminUser>>("/users", { ...filters }, call),
  user: (id: string, call?: Call) =>
    get<UserDetail>(`/users/${encodeURIComponent(id)}`, undefined, call),
  deactivateUser: (id: string, reason: string) =>
    send<AdminUser>("POST", `/users/${encodeURIComponent(id)}/deactivate`, { reason }),
  activateUser: (id: string, reason: string) =>
    send<AdminUser>("POST", `/users/${encodeURIComponent(id)}/activate`, { reason }),

  userCredits: (id: string, params: ListParams = {}, call?: Call) =>
    get<UserCredits>(`/users/${encodeURIComponent(id)}/credits`, { ...params }, call),
  /** `amount` is a signed decimal string. The answer carries at least the new balance. */
  adjustUserCredits: (id: string, input: CreditAdjustInput) =>
    send<Partial<UserCredits>>("POST", `/users/${encodeURIComponent(id)}/credits`, input),

  aiUsage: (filters: AiUsageFilters, call?: Call) =>
    get<AiUsage>("/ai-usage", { ...filters }, call),

  plans: (includeArchived: boolean, call?: Call) =>
    get<{ items: Plan[] }>("/plans", { include_archived: includeArchived }, call),
  createPlan: (input: PlanInput) => send<Plan>("POST", "/plans", input),
  updatePlan: (id: string, input: Partial<Pick<PlanInput, "name" | "description">>) =>
    send<Plan>("PATCH", `/plans/${encodeURIComponent(id)}`, input),
  archivePlan: (id: string) => send<Plan>("POST", `/plans/${encodeURIComponent(id)}/archive`),
  createPrice: (planId: string, input: PriceInput) =>
    send<Price>("POST", `/plans/${encodeURIComponent(planId)}/prices`, input),
  archivePrice: (id: string) => send<Price>("POST", `/prices/${encodeURIComponent(id)}/archive`),

  subscriptions: (filters: SubscriptionFilters, call?: Call) =>
    get<Page<SubscriptionDetail>>("/subscriptions", { ...filters }, call),
  putSubscription: (tenantId: string, input: SubscriptionInput) =>
    send<SubscriptionDetail>("PUT", `/tenants/${encodeURIComponent(tenantId)}/subscription`, input),
  cancelSubscription: (tenantId: string, atPeriodEnd: boolean) =>
    send<SubscriptionDetail>(
      "POST",
      `/tenants/${encodeURIComponent(tenantId)}/subscription/cancel`,
      {
        at_period_end: atPeriodEnd,
      },
    ),

  settings: (call?: Call) => get<{ items: PlatformSetting[] }>("/settings", undefined, call),
  putSetting: (key: string, input: SettingChange) =>
    send<PlatformSetting>("PUT", `/settings/${encodeURIComponent(key)}`, input),
  deleteSetting: (key: string) =>
    send<PlatformSetting>("DELETE", `/settings/${encodeURIComponent(key)}`),

  providers: (call?: Call) => get<{ items: Provider[] }>("/ai/providers", undefined, call),
  createProvider: (input: ProviderInput) => send<Provider>("POST", "/ai/providers", input),
  updateProvider: (id: string, input: ProviderInput) =>
    send<Provider>("PATCH", `/ai/providers/${encodeURIComponent(id)}`, input),
  setDefaultProvider: (id: string) =>
    send<Provider>("POST", `/ai/providers/${encodeURIComponent(id)}/set-default`),
  testProvider: (id: string) =>
    send<ProviderTestResult>("POST", `/ai/providers/${encodeURIComponent(id)}/test`),
  presets: (call?: Call) => get<{ items: Preset[] }>("/ai/presets", undefined, call),
  /** A read, but POST because the body carries the key. Audited server-side (host and kind only). */
  discoverModels: (input: DiscoverModelsInput) =>
    send<DiscoverModelsResult>("POST", "/ai/models/discover", input),
  /** 204 No Content, so it bypasses the JSON decoder. */
  deleteProvider: async (id: string): Promise<void> => {
    const { release } = await apiFetch(withQuery(`/ai/providers/${encodeURIComponent(id)}`), {
      method: "DELETE",
    });
    release();
  },

  audit: (filters: AuditFilters, call?: Call) =>
    get<Page<AuditEntry>>("/audit", { ...filters }, call),
};
