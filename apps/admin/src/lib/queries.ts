import {
  type QueryClient,
  useInfiniteQuery,
  useMutation,
  useQuery,
  useQueryClient,
  keepPreviousData,
} from "@tanstack/react-query";

import {
  type AiUsageFilters,
  type AuditFilters,
  type PlanInput,
  type PriceInput,
  type SubscriptionFilters,
  type SubscriptionInput,
  type TenantFilters,
  type UserFilters,
  adminApi,
} from "./admin-api";
import type { CreditAdjustInput, DiscoverModelsInput, ProviderInput, SettingChange } from "./types";

/**
 * Toast copy for a mutation. `success` may depend on the result and variables; `failure`
 * is the lead-in for the server's message. A failed mutation always raises a toast that
 * stays until dismissed, in addition to any inline error in the dialog.
 */
export interface MutationToast {
  success?: string | ((data: unknown, variables: unknown) => string | { error: string });
  failure: string;
}

declare module "@tanstack/react-query" {
  interface Register {
    mutationMeta: {
      toast?: MutationToast;
      /** The caller renders failures inline, so no error toast is raised. */
      inlineError?: boolean;
    };
  }
}

/** One key factory per resource so mutations can invalidate by prefix. */
export const keys = {
  all: ["admin"] as const,
  me: () => ["admin", "me"] as const,
  overview: (days: number) => ["admin", "overview", days] as const,
  overviewAll: () => ["admin", "overview"] as const,
  tenants: () => ["admin", "tenants"] as const,
  tenantList: (filters: TenantFilters) => ["admin", "tenants", "list", filters] as const,
  tenant: (id: string) => ["admin", "tenants", "detail", id] as const,
  tenantAiUsage: (id: string, days: number) => ["admin", "tenants", "ai-usage", id, days] as const,
  users: () => ["admin", "users"] as const,
  userList: (filters: UserFilters) => ["admin", "users", "list", filters] as const,
  user: (id: string) => ["admin", "users", "detail", id] as const,
  userCredits: (id: string) => ["admin", "users", "credits", id] as const,
  aiUsage: (filters: AiUsageFilters) => ["admin", "ai-usage", filters] as const,
  plans: () => ["admin", "plans"] as const,
  planList: (includeArchived: boolean) => ["admin", "plans", "list", includeArchived] as const,
  subscriptions: () => ["admin", "subscriptions"] as const,
  subscriptionList: (filters: SubscriptionFilters) =>
    ["admin", "subscriptions", "list", filters] as const,
  providers: () => ["admin", "ai-providers"] as const,
  presets: () => ["admin", "ai-presets"] as const,
  settings: () => ["admin", "settings"] as const,
  audit: () => ["admin", "audit"] as const,
  auditList: (filters: AuditFilters) => ["admin", "audit", "list", filters] as const,
};

type KeyGroup = readonly unknown[];

function invalidate(client: QueryClient, ...groups: KeyGroup[]): Promise<unknown> {
  return Promise.all(groups.map((queryKey) => client.invalidateQueries({ queryKey })));
}

const PAGE = 25;

export function useMe() {
  return useQuery({
    queryKey: keys.me(),
    queryFn: ({ signal }) => adminApi.me({ signal }),
    retry: false,
    staleTime: 5 * 60_000,
  });
}

export function useOverview(days: number) {
  return useQuery({
    queryKey: keys.overview(days),
    queryFn: ({ signal }) => adminApi.overview(days, { signal }),
  });
}

export function useTenantList(filters: Omit<TenantFilters, "cursor">) {
  return useInfiniteQuery({
    queryKey: keys.tenantList(filters),
    initialPageParam: undefined as string | undefined,
    queryFn: ({ pageParam, signal }) =>
      adminApi.tenants({ limit: PAGE, ...filters, cursor: pageParam }, { signal }),
    getNextPageParam: (last) => last.next_cursor ?? undefined,
  });
}

export function useTenant(id: string) {
  return useQuery({
    queryKey: keys.tenant(id),
    queryFn: ({ signal }) => adminApi.tenant(id, { signal }),
  });
}

export function useTenantAiUsage(id: string, days: number) {
  return useQuery({
    queryKey: keys.tenantAiUsage(id, days),
    queryFn: ({ signal }) => adminApi.tenantAiUsage(id, days, { signal }),
  });
}

export function useTenantStatusChange(id: string) {
  const client = useQueryClient();
  return useMutation({
    mutationFn: ({ action, reason }: { action: "suspend" | "reactivate"; reason: string }) =>
      action === "suspend"
        ? adminApi.suspendTenant(id, reason)
        : adminApi.reactivateTenant(id, reason),
    meta: {
      toast: {
        success: (_data, variables) =>
          (variables as { action: string }).action === "suspend"
            ? "Tenant suspended"
            : "Tenant reactivated",
        failure: "Could not change the tenant status",
      },
    },
    onSuccess: () => invalidate(client, keys.tenants(), keys.overviewAll(), keys.audit()),
  });
}

export function useUserList(filters: Omit<UserFilters, "cursor">) {
  return useInfiniteQuery({
    queryKey: keys.userList(filters),
    initialPageParam: undefined as string | undefined,
    queryFn: ({ pageParam, signal }) =>
      adminApi.users({ limit: PAGE, ...filters, cursor: pageParam }, { signal }),
    getNextPageParam: (last) => last.next_cursor ?? undefined,
  });
}

export function useUser(id: string) {
  return useQuery({
    queryKey: keys.user(id),
    queryFn: ({ signal }) => adminApi.user(id, { signal }),
  });
}

export function useUserStatusChange(id: string) {
  const client = useQueryClient();
  return useMutation({
    mutationFn: ({ action, reason }: { action: "activate" | "deactivate"; reason: string }) =>
      action === "deactivate"
        ? adminApi.deactivateUser(id, reason)
        : adminApi.activateUser(id, reason),
    meta: {
      toast: {
        success: (_data, variables) =>
          (variables as { action: string }).action === "deactivate"
            ? "User deactivated"
            : "User activated",
        failure: "Could not change the user status",
      },
    },
    onSuccess: () => invalidate(client, keys.users(), keys.overviewAll(), keys.audit()),
  });
}

export function useUserCredits(id: string) {
  return useInfiniteQuery({
    queryKey: keys.userCredits(id),
    initialPageParam: undefined as string | undefined,
    queryFn: ({ pageParam, signal }) =>
      adminApi.userCredits(id, { limit: PAGE, cursor: pageParam }, { signal }),
    getNextPageParam: (last) => last.next_cursor ?? undefined,
  });
}

export function useAdjustUserCredits(id: string) {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (input: CreditAdjustInput) => adminApi.adjustUserCredits(id, input),
    meta: { toast: { success: "Credits updated", failure: "Could not update the credits" } },
    onSuccess: () => invalidate(client, keys.userCredits(id), keys.audit()),
  });
}

/** Pass `null` to hold the request until the range is valid. */
export function useAiUsage(filters: AiUsageFilters | null) {
  return useQuery({
    queryKey: keys.aiUsage(filters ?? { from: "", to: "" }),
    queryFn: ({ signal }) => adminApi.aiUsage(filters as AiUsageFilters, { signal }),
    enabled: filters !== null,
    placeholderData: keepPreviousData,
  });
}

export function usePlans(includeArchived: boolean) {
  return useQuery({
    queryKey: keys.planList(includeArchived),
    queryFn: ({ signal }) => adminApi.plans(includeArchived, { signal }),
  });
}

/** Active plans for pickers; shares the cache with the plans screen. */
export function useActivePlans() {
  return usePlans(false);
}

export function usePlanMutations() {
  const client = useQueryClient();
  const done = () => invalidate(client, keys.plans(), keys.subscriptions(), keys.audit());
  return {
    create: useMutation({
      mutationFn: (input: PlanInput) => adminApi.createPlan(input),
      meta: { toast: { success: "Plan created", failure: "Could not create the plan" } },
      onSuccess: done,
    }),
    update: useMutation({
      mutationFn: ({ id, ...input }: { id: string; name?: string; description?: string }) =>
        adminApi.updatePlan(id, input),
      meta: { toast: { success: "Plan updated", failure: "Could not update the plan" } },
      onSuccess: done,
    }),
    archive: useMutation({
      mutationFn: (id: string) => adminApi.archivePlan(id),
      meta: { toast: { success: "Plan archived", failure: "Could not archive the plan" } },
      onSuccess: done,
    }),
    addPrice: useMutation({
      mutationFn: ({ planId, ...input }: PriceInput & { planId: string }) =>
        adminApi.createPrice(planId, input),
      meta: { toast: { success: "Price added", failure: "Could not add the price" } },
      onSuccess: done,
    }),
    archivePrice: useMutation({
      mutationFn: (id: string) => adminApi.archivePrice(id),
      meta: { toast: { success: "Price archived", failure: "Could not archive the price" } },
      onSuccess: done,
    }),
  };
}

export function useSubscriptionList(filters: Omit<SubscriptionFilters, "cursor">) {
  return useInfiniteQuery({
    queryKey: keys.subscriptionList(filters),
    initialPageParam: undefined as string | undefined,
    queryFn: ({ pageParam, signal }) =>
      adminApi.subscriptions({ limit: PAGE, ...filters, cursor: pageParam }, { signal }),
    getNextPageParam: (last) => last.next_cursor ?? undefined,
  });
}

export function useSubscriptionMutations() {
  const client = useQueryClient();
  const done = () =>
    invalidate(client, keys.subscriptions(), keys.tenants(), keys.overviewAll(), keys.audit());
  return {
    put: useMutation({
      mutationFn: ({ tenantId, ...input }: SubscriptionInput & { tenantId: string }) =>
        adminApi.putSubscription(tenantId, input),
      meta: {
        toast: { success: "Subscription saved", failure: "Could not save the subscription" },
      },
      onSuccess: done,
    }),
    cancel: useMutation({
      mutationFn: ({ tenantId, atPeriodEnd }: { tenantId: string; atPeriodEnd: boolean }) =>
        adminApi.cancelSubscription(tenantId, atPeriodEnd),
      meta: {
        toast: {
          success: (_data, variables) =>
            (variables as { atPeriodEnd: boolean }).atPeriodEnd
              ? "Subscription will cancel at the end of the period"
              : "Subscription canceled",
          failure: "Could not cancel the subscription",
        },
      },
      onSuccess: done,
    }),
  };
}

export function useProviders() {
  return useQuery({
    queryKey: keys.providers(),
    queryFn: ({ signal }) => adminApi.providers({ signal }),
  });
}

/** Static server data (same for every caller), so it is fetched once per session. */
const PRESETS_STALE_MS = 60 * 60 * 1000;

export function useAiPresets() {
  return useQuery({
    queryKey: keys.presets(),
    queryFn: ({ signal }) => adminApi.presets({ signal }),
    staleTime: PRESETS_STALE_MS,
    select: (data) => data.items,
  });
}

/**
 * Lists the models a provider offers. The body can carry a typed API key, so the
 * mutation is dropped from the cache the moment nothing observes it (`gcTime: 0`) and the
 * dialog resets it on close. Failures are shown inline, with a retry, not as a toast.
 */
export function useDiscoverModels() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (input: DiscoverModelsInput) => adminApi.discoverModels(input),
    gcTime: 0,
    meta: { inlineError: true },
    // Discovery is audited server-side, so the audit list is stale afterwards.
    onSuccess: () => invalidate(client, keys.audit()),
  });
}

export function useSettings() {
  return useQuery({
    queryKey: keys.settings(),
    queryFn: ({ signal }) => adminApi.settings({ signal }),
  });
}

export function useSettingMutations() {
  const client = useQueryClient();
  const done = () => invalidate(client, keys.settings(), keys.audit());
  return {
    save: useMutation({
      mutationFn: ({ key, ...input }: SettingChange & { key: string }) =>
        adminApi.putSetting(key, input),
      gcTime: 0, // variables may hold a typed secret
      meta: { toast: { success: "Setting saved", failure: "Could not save the setting" } },
      onSuccess: done,
    }),
    reset: useMutation({
      mutationFn: (key: string) => adminApi.deleteSetting(key),
      meta: { toast: { success: "Setting reset", failure: "Could not reset the setting" } },
      onSuccess: done,
    }),
  };
}

export function useProviderMutations() {
  const client = useQueryClient();
  const done = () => invalidate(client, keys.providers(), keys.audit());
  return {
    create: useMutation({
      mutationFn: (input: ProviderInput) => adminApi.createProvider(input),
      gcTime: 0, // variables may hold the typed API key
      meta: { toast: { success: "Provider added", failure: "Could not add the provider" } },
      onSuccess: done,
    }),
    update: useMutation({
      mutationFn: ({ id, ...input }: ProviderInput & { id: string }) =>
        adminApi.updateProvider(id, input),
      gcTime: 0, // variables may hold a replacement API key
      meta: { toast: { success: "Provider updated", failure: "Could not update the provider" } },
      onSuccess: done,
    }),
    setDefault: useMutation({
      mutationFn: (id: string) => adminApi.setDefaultProvider(id),
      meta: {
        toast: { success: "Default provider changed", failure: "Could not change the default" },
      },
      onSuccess: done,
    }),
    test: useMutation({
      mutationFn: (id: string) => adminApi.testProvider(id),
      // The page reports the result itself; a toast would say it twice.
      meta: { inlineError: true },
    }),
    remove: useMutation({
      mutationFn: (id: string) => adminApi.deleteProvider(id),
      meta: { toast: { success: "Provider deleted", failure: "Could not delete the provider" } },
      onSuccess: done,
    }),
  };
}

export function useAuditList(filters: Omit<AuditFilters, "cursor">) {
  return useInfiniteQuery({
    queryKey: keys.auditList(filters),
    initialPageParam: undefined as string | undefined,
    queryFn: ({ pageParam, signal }) =>
      adminApi.audit({ limit: PAGE, ...filters, cursor: pageParam }, { signal }),
    getNextPageParam: (last) => last.next_cursor ?? undefined,
  });
}
