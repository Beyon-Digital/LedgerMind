/**
 * In-memory implementation of the admin API contract (docs/admin/api-contract.md).
 *
 * Used two ways:
 *  - `fakeFetch(backend)` is a `fetch` replacement for vitest component tests.
 *  - `scripts/mock-server.mjs` serves it over HTTP for driving the SPA in a browser.
 *
 * Keep this file free of path aliases and runtime-only TypeScript features (enums,
 * parameter properties) so Node can run it directly through type stripping.
 * Money never touches a float: amounts are strings and sums use BigInt at 4 dp.
 */
import type {
  AdminUser,
  AuditEntry,
  CreditEntry,
  EvalUsageRow,
  OverviewAi,
  Plan,
  Preset,
  Price,
  Provider,
  SubscriptionDetail,
  Tenant,
  TenantAiUsage,
  TenantDetail,
  TenantMember,
  TenantUsageRank,
  UsageRow,
  UserDetail,
} from "../lib/types";

export interface FakeResponse {
  status: number;
  body?: unknown;
}

export interface FakeCall {
  method: string;
  path: string;
  query: Record<string, string>;
  body: unknown;
}

export interface FakeBackendOptions {
  subject?: string;
  scopes?: string[];
  /** Number of seeded tenants. Default 60, enough for several 25-row pages. */
  tenantCount?: number;
  now?: () => Date;
}

type Json = Record<string, unknown>;

const ADMIN_SUBJECT = "00000000-0000-4000-8000-000000000001";

function uuid(prefix: number, n: number): string {
  const hex = n.toString(16).padStart(12, "0");
  return `${prefix.toString(16).padStart(8, "0")}-0000-4000-8000-${hex}`;
}

/** Hosts that need neither https nor a key. */
const LOCAL_HOSTS = new Set(["localhost", "127.0.0.1", "host.docker.internal"]);

function envelope(status: number, code: string, message: string): FakeResponse {
  return { status, body: { error: { code, message } } };
}

/** The preset catalogue served by `GET /ai/presets`; the real list lives in apps/core. */
const PRESETS: Preset[] = [
  {
    id: "openai",
    label: "OpenAI",
    description: "GPT models through the OpenAI API.",
    kind: "openai",
    endpoint: "https://api.openai.com/v1",
    endpoint_hint: null,
    wire_api: "chat_completions",
    wire_api_choices: ["chat_completions", "responses"],
    api_key: "required",
    supports_discovery: true,
    docs_url: "https://platform.openai.com/docs/api-reference",
    suggested_code: "openai",
  },
  {
    id: "anthropic",
    label: "Anthropic",
    description: "Claude models through the native Messages API or the OpenAI-compatible endpoint.",
    kind: "openai",
    endpoint: "https://api.anthropic.com/v1",
    endpoint_hint: null,
    wire_api: "chat_completions",
    wire_api_choices: ["chat_completions", "anthropic_messages"],
    api_key: "required",
    supports_discovery: true,
    docs_url: "https://docs.anthropic.com/en/api/openai-sdk",
    suggested_code: "anthropic",
  },
  {
    id: "openrouter",
    label: "OpenRouter",
    description: "One key for models from many labs.",
    kind: "openai",
    endpoint: "https://openrouter.ai/api/v1",
    endpoint_hint: null,
    wire_api: "chat_completions",
    wire_api_choices: ["chat_completions", "responses"],
    api_key: "required",
    supports_discovery: true,
    docs_url: "https://openrouter.ai/docs",
    suggested_code: "openrouter",
  },
  {
    id: "azure-openai",
    label: "Azure OpenAI",
    description: "Models deployed in your own Azure resource.",
    kind: "azure_openai",
    endpoint: null,
    endpoint_hint: "https://<resource>.openai.azure.com/openai/v1",
    wire_api: "chat_completions",
    wire_api_choices: ["chat_completions", "responses"],
    api_key: "required",
    supports_discovery: false,
    docs_url: "https://learn.microsoft.com/azure/ai-services/openai/",
    suggested_code: "azure-openai",
  },
  {
    id: "google-gemini",
    label: "Google Gemini",
    description: "Gemini models through the OpenAI-compatible endpoint.",
    kind: "openai",
    endpoint: "https://generativelanguage.googleapis.com/v1beta/openai",
    endpoint_hint: null,
    wire_api: "chat_completions",
    wire_api_choices: ["chat_completions"],
    api_key: "required",
    supports_discovery: true,
    docs_url: "https://ai.google.dev/gemini-api/docs/openai",
    suggested_code: "gemini",
  },
  {
    id: "groq",
    label: "Groq",
    description: "Fast inference for open models.",
    kind: "openai",
    endpoint: "https://api.groq.com/openai/v1",
    endpoint_hint: null,
    wire_api: "chat_completions",
    wire_api_choices: ["chat_completions", "responses"],
    api_key: "required",
    supports_discovery: true,
    docs_url: "https://console.groq.com/docs",
    suggested_code: "groq",
  },
  {
    id: "mistral",
    label: "Mistral",
    description: "Mistral and Codestral models.",
    kind: "openai",
    endpoint: "https://api.mistral.ai/v1",
    endpoint_hint: null,
    wire_api: "chat_completions",
    wire_api_choices: ["chat_completions"],
    api_key: "required",
    supports_discovery: true,
    docs_url: "https://docs.mistral.ai/api/",
    suggested_code: "mistral",
  },
  {
    id: "deepseek",
    label: "DeepSeek",
    description: "DeepSeek chat and reasoning models.",
    kind: "openai",
    endpoint: "https://api.deepseek.com/v1",
    endpoint_hint: null,
    wire_api: "chat_completions",
    wire_api_choices: ["chat_completions"],
    api_key: "required",
    supports_discovery: true,
    docs_url: "https://api-docs.deepseek.com/",
    suggested_code: "deepseek",
  },
  {
    id: "xai",
    label: "xAI",
    description: "Grok models.",
    kind: "openai",
    endpoint: "https://api.x.ai/v1",
    endpoint_hint: null,
    wire_api: "chat_completions",
    wire_api_choices: ["chat_completions", "responses"],
    api_key: "required",
    supports_discovery: true,
    docs_url: "https://docs.x.ai/",
    suggested_code: "xai",
  },
  {
    id: "together",
    label: "Together AI",
    description: "Open models hosted by Together.",
    kind: "openai",
    endpoint: "https://api.together.xyz/v1",
    endpoint_hint: null,
    wire_api: "chat_completions",
    wire_api_choices: ["chat_completions", "responses"],
    api_key: "required",
    supports_discovery: true,
    docs_url: "https://docs.together.ai/",
    suggested_code: "together",
  },
  {
    id: "ollama",
    label: "Ollama",
    description: "Models running on this machine.",
    kind: "openai",
    endpoint: "http://host.docker.internal:11434/v1",
    endpoint_hint: null,
    wire_api: "chat_completions",
    wire_api_choices: ["chat_completions", "responses"],
    api_key: "none",
    supports_discovery: true,
    docs_url: "https://github.com/ollama/ollama/blob/main/docs/openai.md",
    suggested_code: "ollama",
  },
  {
    id: "lm-studio",
    label: "LM Studio",
    description: "Models served by LM Studio on this machine.",
    kind: "openai",
    endpoint: "http://host.docker.internal:1234/v1",
    endpoint_hint: null,
    wire_api: "chat_completions",
    wire_api_choices: ["chat_completions", "responses"],
    api_key: "optional",
    supports_discovery: true,
    docs_url: "https://lmstudio.ai/docs/app/api/endpoints/openai",
    suggested_code: "lm-studio",
  },
  {
    id: "custom-openai-compatible",
    label: "Custom (OpenAI-compatible)",
    description: "Any service that speaks the OpenAI API.",
    kind: "openai",
    endpoint: null,
    endpoint_hint: "https://llm.example.com/v1",
    wire_api: "chat_completions",
    wire_api_choices: ["chat_completions", "responses"],
    api_key: "optional",
    supports_discovery: true,
    docs_url: "https://platform.openai.com/docs/api-reference",
    suggested_code: "custom",
  },
  {
    id: "mock",
    label: "Mock",
    description: "A built-in stand-in model for testing. No network calls.",
    kind: "mock",
    endpoint: null,
    endpoint_hint: null,
    wire_api: "chat_completions",
    wire_api_choices: ["chat_completions"],
    api_key: "none",
    supports_discovery: false,
    docs_url: "https://platform.openai.com/docs/api-reference",
    suggested_code: "mock",
  },
];

const OPENAI_MODELS = [
  "gpt-4.1",
  "gpt-4.1-mini",
  "gpt-4o",
  "gpt-4o-mini",
  "gpt-5",
  "gpt-5-mini",
  "o3",
  "o4-mini",
  "text-embedding-3-large",
];
// No gpt-4o-mini here, so an edited Azure provider that has it shows "not in provider list".
const AZURE_MODELS = ["gpt-4.1", "gpt-4o", "gpt-5", "gpt-5-mini", "o4-mini"];
const OPENROUTER_MODELS = [
  "anthropic/claude-sonnet-4.5",
  "google/gemini-2.5-pro",
  "meta-llama/llama-3.3-70b-instruct",
  "openai/gpt-5",
  "openai/gpt-5-mini",
];
const OLLAMA_MODELS = ["llama3.2:3b", "mistral-nemo", "qwen2.5-coder:7b"];

function modelList(kind: string, endpoint: string, key: string | undefined): string[] {
  if (key === "sk-many") {
    return Array.from({ length: 1200 }, (_, i) => `model-${String(i + 1).padStart(4, "0")}`);
  }
  if (kind === "mock") return ["mock-1"];
  if (kind === "azure_openai") return AZURE_MODELS;
  if (endpoint.includes("openrouter.ai")) return OPENROUTER_MODELS;
  if (endpoint.includes(":11434") || endpoint.includes(":1234")) return OLLAMA_MODELS;
  return OPENAI_MODELS;
}

/**
 * Deterministic AI usage for the tenant at `index` over a `days`-day window, scaled by
 * the window so a range change shows different figures. Every seventh tenant has no runs
 * and every fourth ran evals.
 */
function seededUsage(index: number, days: number): { chat: UsageRow[]; eval: EvalUsageRow[] } {
  if (index % 7 === 6) return { chat: [], eval: [] };
  const row = (provider: string, model: string, runs: number, perRun: number): UsageRow => {
    const tokens = runs * perRun + index * 7;
    const prompt = Math.floor((tokens * 4) / 5);
    return {
      provider_id: provider,
      model_id: model,
      runs,
      tokens,
      prompt_tokens: prompt,
      completion_tokens: tokens - prompt,
    };
  };
  const chat = [
    row("azure-prod", "gpt-4o", (3 + (index % 5) * 2) * days, 1500),
    row("azure-prod", "gpt-4o-mini", (1 + (index % 3)) * days, 900),
  ];
  if (index % 6 === 0) {
    chat.push(row("openrouter-eu", "anthropic/claude-sonnet-4.5-2025-09-29", days, 2100));
  }
  const evalRuns = index % 4 === 0 ? Math.max(1, Math.floor(days / 15)) : 0;
  const evalRows =
    evalRuns > 0
      ? [
          {
            provider_id: "azure-prod",
            model_id: "gpt-4o",
            runs: evalRuns,
            tokens: evalRuns * 40_000,
          },
        ]
      : [];
  return { chat, eval: evalRows };
}

/** Fold usage rows by (provider, model), as the server's rollup does. */
function mergeRows<T extends { provider_id: string; model_id: string; tokens: number }>(
  rows: T[],
  add: (into: T, from: T) => void,
): T[] {
  const merged = new Map<string, T>();
  for (const row of rows) {
    const key = `${row.provider_id}/${row.model_id}`;
    const existing = merged.get(key);
    if (existing) add(existing, row);
    else merged.set(key, { ...row });
  }
  return [...merged.values()].sort((a, b) => b.tokens - a.tokens);
}

const sum = (values: number[]) => values.reduce((total, value) => total + value, 0);

/** The overview samples at most this many of the newest active workspaces. */
const AI_TENANT_CAP = 200;

const invalid = (message: string) => envelope(422, "INVALID", message);
const conflict = (message: string) => envelope(409, "CONFLICT", message);
const notFound = (what: string) => envelope(404, "NOT_FOUND", `${what} not found.`);

/** "499.5" -> 4995000n (4 dp). Returns null when not a decimal with <= 4 dp. */
function scaled(amount: string): bigint | null {
  const match = /^(\d+)(?:\.(\d{1,4}))?$/.exec(amount);
  if (!match) return null;
  const integer = match[1] ?? "0";
  const fraction = (match[2] ?? "").padEnd(4, "0");
  return BigInt(integer) * 10000n + BigInt(fraction);
}

function unscaled(value: bigint): string {
  const integer = value / 10000n;
  const fraction = (value % 10000n).toString().padStart(4, "0");
  return `${integer}.${fraction}`;
}

/** Credits are decimal strings with six places. "12.5" is 12500000n; null when not a decimal. */
function microOf(value: string, signed = false): bigint | null {
  const match = (signed ? /^([+-]?)(\d+)(?:\.(\d{1,6}))?$/ : /^()(\d+)(?:\.(\d{1,6}))?$/).exec(
    value,
  );
  if (!match) return null;
  const micro = BigInt(match[2] ?? "0") * 1000000n + BigInt((match[3] ?? "").padEnd(6, "0"));
  return match[1] === "-" ? -micro : micro;
}

function microString(value: bigint): string {
  const abs = value < 0n ? -value : value;
  const fraction = (abs % 1000000n).toString().padStart(6, "0");
  return `${value < 0n ? "-" : ""}${abs / 1000000n}.${fraction}`;
}

function paginate<T>(rows: T[], query: Record<string, string>): FakeResponse {
  const rawLimit = query.limit;
  let limit = 50;
  if (rawLimit !== undefined) {
    limit = Number(rawLimit);
    if (!Number.isInteger(limit) || limit < 1 || limit > 200) {
      return invalid("limit must be between 1 and 200.");
    }
  }
  let offset = 0;
  if (query.cursor) {
    const parsed = Number(Buffer.from(query.cursor, "base64url").toString("utf8"));
    if (!Number.isInteger(parsed) || parsed < 0) return invalid("Invalid cursor.");
    offset = parsed;
  }
  const items = rows.slice(offset, offset + limit);
  const next = offset + limit < rows.length ? offset + limit : null;
  return {
    status: 200,
    body: {
      items,
      next_cursor: next === null ? null : Buffer.from(String(next)).toString("base64url"),
    },
  };
}

function rejectUnknown(body: Json, allowed: string[]): FakeResponse | null {
  const extra = Object.keys(body).filter((key) => !allowed.includes(key));
  return extra.length > 0 ? invalid(`Unknown field: ${extra[0]}.`) : null;
}

export function createFakeBackend(options: FakeBackendOptions = {}) {
  const subject = options.subject ?? ADMIN_SUBJECT;
  const scopes = options.scopes ?? ["openid", "platform:admin"];
  const clock = options.now ?? (() => new Date());
  const iso = () => clock().toISOString().replace("Z", "+00:00");
  const daysAgo = (days: number) =>
    new Date(clock().getTime() - days * 86400000).toISOString().replace("Z", "+00:00");

  let seq = 1000;
  const nextId = (prefix: number) => uuid(prefix, ++seq);

  const calls: FakeCall[] = [];
  /** Tokens revoked through POST /session/revoke; later requests with them get 401. */
  const revokedTokens = new Set<string>();
  const secrets = new Map<string, string>();

  // ---- seed ------------------------------------------------------------------
  const plans: Plan[] = [];
  const addPlan = (code: string, name: string, description: string): Plan => {
    const plan: Plan = {
      id: nextId(3),
      code,
      name,
      description,
      status: "ACTIVE",
      created_at: daysAgo(120),
      updated_at: daysAgo(120),
      prices: [],
    };
    plans.push(plan);
    return plan;
  };
  const addPrice = (
    plan: Plan,
    currency: string,
    interval: "MONTH" | "YEAR",
    amount: string,
  ): Price => {
    const price: Price = {
      id: nextId(4),
      plan_id: plan.id,
      currency,
      interval,
      amount,
      status: "ACTIVE",
      created_at: daysAgo(100),
    };
    plan.prices.push(price);
    return price;
  };
  const starter = addPlan("starter", "Starter", "For small teams getting started.");
  const growth = addPlan("growth", "Growth", "For growing businesses with several entities.");
  const scale = addPlan("scale", "Scale", "Custom limits and priority support.");
  addPrice(starter, "INR", "MONTH", "499.0000");
  addPrice(starter, "INR", "YEAR", "4990.0000");
  addPrice(growth, "INR", "MONTH", "1999.0000");
  addPrice(growth, "USD", "MONTH", "29.9900");
  addPrice(scale, "INR", "YEAR", "99999.5000");

  const tenantCount = options.tenantCount ?? 60;
  const tenantRows: { tenant: Tenant; entity_status: string }[] = [];
  const members = new Map<string, TenantMember[]>();
  const users: AdminUser[] = [];
  const memberships = new Map<
    string,
    { tenant_id: string; tenant_name: string; role: string; granted_scopes: string[] }[]
  >();

  const addUser = (
    first: string,
    last: string,
    email: string,
    id?: string,
    active = true,
  ): AdminUser => {
    const user: AdminUser = {
      id: id ?? nextId(2),
      email,
      first_name: first,
      last_name: last,
      is_active: active,
      created_at: daysAgo(80 - users.length),
      tenant_count: 0,
    };
    users.push(user);
    memberships.set(user.id, []);
    return user;
  };
  addUser("Ada", "Admin", "ada.admin@ledgermind.test", subject);
  const userCount = Math.max(12, Math.floor(tenantCount * 0.7));
  const surnames = [
    "Rao",
    "Shah",
    "Iyer",
    "Khan",
    "Mehta",
    "Nair",
    "Das",
    "Bose",
    "Patel",
    "Singh",
  ];
  for (let i = 0; i < userCount; i += 1) {
    const last = surnames[i % surnames.length] ?? "Rao";
    addUser(`User${i + 1}`, last, `user${i + 1}@example.test`, undefined, i % 9 !== 8);
  }

  const subscriptions: SubscriptionDetail[] = [];
  const planFor = (i: number) => [starter, growth, scale][i % 3] as Plan;

  const buildSubscription = (
    tenant: Tenant,
    plan: Plan,
    price: Price,
    status: SubscriptionDetail["status"],
    ageDays: number,
  ): SubscriptionDetail => ({
    id: nextId(5),
    tenant_id: tenant.id,
    tenant_name: tenant.name,
    plan_id: plan.id,
    plan_code: plan.code,
    plan_name: plan.name,
    price_id: price.id,
    currency: price.currency,
    interval: price.interval,
    amount: price.amount,
    status,
    trial_ends_at: status === "TRIALING" ? daysAgo(-10) : null,
    current_period_start: daysAgo(ageDays % 28),
    current_period_end: daysAgo((ageDays % 28) - 30),
    cancel_at_period_end: false,
    canceled_at: status === "CANCELED" ? daysAgo(3) : null,
    created_at: daysAgo(ageDays),
    updated_at: daysAgo(1),
  });

  const names = [
    "Acme",
    "Northwind",
    "Globex",
    "Initech",
    "Umbrella",
    "Hooli",
    "Stark",
    "Wayne",
    "Wonka",
    "Tyrell",
  ];
  const statuses: SubscriptionDetail["status"][] = [
    "ACTIVE",
    "ACTIVE",
    "TRIALING",
    "PAST_DUE",
    "CANCELED",
    "ACTIVE",
  ];
  for (let i = 0; i < tenantCount; i += 1) {
    const tenant: Tenant = {
      id: nextId(1),
      name: `${names[i % names.length]} ${["Traders", "Labs", "Foods", "Logistics", "Studio"][i % 5]} ${i + 1}`,
      tier: i % 4 === 0 ? "enterprise" : "standard",
      region: i % 3 === 0 ? "eu-west" : "ap-south",
      status: i % 17 === 16 ? "PROVISIONING" : i % 23 === 22 ? "FAILED" : "ACTIVE",
      created_at: daysAgo(i * 1.5 + 1),
      member_count: 0,
      subscription: null,
    };
    tenantRows.push({ tenant, entity_status: "ACTIVE" });
    members.set(tenant.id, []);
    // Members: 1 to 3 users each.
    const memberTotal = 1 + (i % 3);
    for (let m = 0; m < memberTotal; m += 1) {
      const user = users[(i + m) % users.length] as AdminUser;
      members.get(tenant.id)?.push({
        user_id: user.id,
        email: user.email,
        role: m === 0 ? "owner" : "member",
        granted_scopes: m === 0 ? [] : ["ledger:read"],
      });
      memberships.get(user.id)?.push({
        tenant_id: tenant.id,
        tenant_name: tenant.name,
        role: m === 0 ? "owner" : "member",
        granted_scopes: m === 0 ? [] : ["ledger:read"],
      });
      user.tenant_count += 1;
    }
    tenant.member_count = memberTotal;
    if (i % 5 !== 4) {
      const plan = planFor(i);
      const price = (plan.prices[i % plan.prices.length] ?? plan.prices[0]) as Price;
      const subscription = buildSubscription(
        tenant,
        plan,
        price,
        statuses[i % statuses.length] ?? "ACTIVE",
        i * 2 + 3,
      );
      subscriptions.push(subscription);
      tenant.subscription = {
        plan_code: plan.code,
        plan_name: plan.name,
        status: subscription.status,
      };
    }
  }

  const providers: Provider[] = [];
  const addProvider = (
    input: Partial<Provider> & { code: string; kind: Provider["kind"]; label: string },
    key?: string,
  ) => {
    const provider: Provider = {
      id: nextId(6),
      endpoint: null,
      deployment: null,
      api_version: null,
      model_ids: [],
      wire_api: "chat_completions",
      preset: null,
      input_credits_per_1k: null,
      output_credits_per_1k: null,
      credit_multiplier: "1.000000",
      enabled: true,
      is_default: false,
      has_secret: false,
      secret_hint: null,
      created_at: daysAgo(40),
      updated_at: daysAgo(40),
      ...input,
    };
    if (key) {
      secrets.set(provider.id, key);
      provider.has_secret = true;
      provider.secret_hint = key.slice(-4);
    }
    providers.push(provider);
    return provider;
  };
  addProvider(
    {
      code: "azure-prod",
      kind: "azure_openai",
      label: "Azure OpenAI production",
      endpoint: "https://ledgermind.openai.azure.com",
      deployment: "gpt-4o",
      api_version: "2024-10-21",
      model_ids: ["gpt-4o", "gpt-4o-mini"],
      input_credits_per_1k: "1.200000",
      output_credits_per_1k: "3.600000",
      credit_multiplier: "2.000000",
      is_default: true,
    },
    "sk-seeded-secret-9f3a",
  );
  addProvider({ code: "mock-local", kind: "mock", label: "Mock model", model_ids: ["mock-1"] });

  const audit: AuditEntry[] = [];
  const record = (action: string, targetType: string, targetId: string, payload: Json) => {
    audit.unshift({
      id: nextId(7),
      actor_id: subject,
      action,
      target_type: targetType,
      target_id: targetId,
      payload: JSON.parse(
        JSON.stringify(payload, (key, value) => (key === "api_key" ? "[redacted]" : value)),
      ) as Json,
      created_at: iso(),
    });
  };
  record("plan.create", "plan", starter.id, { code: "starter" });

  // ---- helpers ---------------------------------------------------------------
  const tenantStatus = (row: { tenant: Tenant; entity_status: string }): Tenant["status"] =>
    row.entity_status === "SUSPENDED" ? "SUSPENDED" : row.tenant.status;
  const toTenant = (row: { tenant: Tenant; entity_status: string }): Tenant => ({
    ...row.tenant,
    status: tenantStatus(row),
    subscription: currentSubscriptionSummary(row.tenant.id),
  });
  const liveSubscription = (tenantId: string) =>
    subscriptions.find((s) => s.tenant_id === tenantId && s.status !== "CANCELED");
  const anySubscription = (tenantId: string) =>
    liveSubscription(tenantId) ??
    [...subscriptions].reverse().find((s) => s.tenant_id === tenantId);
  const currentSubscriptionSummary = (tenantId: string): Tenant["subscription"] => {
    const sub = anySubscription(tenantId);
    return sub ? { plan_code: sub.plan_code, plan_name: sub.plan_name, status: sub.status } : null;
  };
  const toTenantDetail = (row: { tenant: Tenant; entity_status: string }): TenantDetail => {
    const base = toTenant(row);
    return {
      ...base,
      entity_status: row.entity_status,
      members: members.get(row.tenant.id) ?? [],
      subscription: anySubscription(row.tenant.id) ?? null,
    };
  };
  const toUserDetail = (user: AdminUser): UserDetail => ({
    ...user,
    memberships: memberships.get(user.id) ?? [],
  });

  const requireReason = (body: Json): FakeResponse | string => {
    const extra = rejectUnknown(body, ["reason"]);
    if (extra) return extra;
    const reason = body.reason;
    if (typeof reason !== "string" || reason.trim() === "") return invalid("reason is required.");
    return reason.trim();
  };

  const providerBody = (provider: Provider): Provider => ({ ...provider });

  /** Mirrors the backend's limit rules: 16..1000000 output, 1024..10000000 context, output <= context. */
  const limitsProblem = (body: Json, current?: Provider): FakeResponse | null => {
    const pick = (key: "max_output_tokens" | "context_window") =>
      key in body ? body[key] : (current?.[key] ?? null);
    const output = pick("max_output_tokens");
    const context = pick("context_window");
    const bad = (value: unknown, min: number, max: number) =>
      value !== null &&
      (!Number.isInteger(value) || (value as number) < min || (value as number) > max);
    if (bad(output, 16, 1_000_000))
      return invalid("max_output_tokens must be between 16 and 1000000.");
    if (bad(context, 1_024, 10_000_000))
      return invalid("context_window must be between 1024 and 10000000.");
    if (typeof output === "number" && typeof context === "number" && output > context)
      return invalid("max_output_tokens cannot exceed context_window.");
    return null;
  };

  const wireApiProblem = (body: Json, kind: string): FakeResponse | null => {
    if (!("wire_api" in body)) return null;
    if (
      body.wire_api !== "chat_completions" &&
      body.wire_api !== "responses" &&
      body.wire_api !== "anthropic_messages"
    )
      return invalid("wire_api must be chat_completions, responses or anthropic_messages.");
    if (kind === "mock" && body.wire_api !== "chat_completions")
      return invalid("A mock provider always uses chat_completions.");
    return null;
  };

  /** Credit rates are decimal strings (or null to clear); the multiplier is above 0 and at most 1000. */
  const pricingProblem = (body: Json): FakeResponse | null => {
    for (const key of ["input_credits_per_1k", "output_credits_per_1k"] as const) {
      if (!(key in body) || body[key] === null) continue;
      const value = body[key];
      if (typeof value !== "string" || microOf(value) === null)
        return invalid(`${key} must be a decimal string with at most 6 decimal places.`);
    }
    if ("credit_multiplier" in body) {
      const value = body.credit_multiplier;
      const micro = typeof value === "string" ? microOf(value) : null;
      if (micro === null)
        return invalid("credit_multiplier must be a decimal string with at most 6 decimal places.");
      if (micro <= 0n || micro > 1000000000n)
        return invalid("credit_multiplier must be greater than 0 and at most 1000.");
    }
    return null;
  };

  /** The pricing fields of a validated body, normalised to six places. */
  const pricingFields = (body: Json): Partial<Provider> => {
    const out: Partial<Provider> = {};
    for (const key of ["input_credits_per_1k", "output_credits_per_1k"] as const) {
      if (key in body)
        out[key] = body[key] === null ? null : microString(microOf(String(body[key])) ?? 0n);
    }
    if ("credit_multiplier" in body)
      out.credit_multiplier = microString(microOf(String(body.credit_multiplier)) ?? 0n);
    return out;
  };

  /** One user's credit ledger, newest first. A new user starts with a signup grant of 100. */
  const ledgers = new Map<string, { balance: bigint; entries: CreditEntry[] }>();
  const ledgerFor = (user: AdminUser) => {
    let ledger = ledgers.get(user.id);
    if (!ledger) {
      ledger = { balance: 100000000n, entries: [] };
      ledger.entries.push({
        id: nextId(8),
        at: user.created_at,
        kind: "SIGNUP",
        amount: microString(100000000n),
        balance_after: microString(100000000n),
        memo: "Welcome credits",
      });
      ledgers.set(user.id, ledger);
    }
    return ledger;
  };

  /** Usage rows for a date range: a few runs per day on every listed model, priced by its provider. */
  const aiUsage = (query: Record<string, string>): FakeResponse => {
    const dayPattern = /^\d{4}-\d{2}-\d{2}$/;
    const from = query.from ?? "";
    const to = query.to ?? "";
    if (!dayPattern.test(from) || !dayPattern.test(to))
      return invalid("from and to must be dates in YYYY-MM-DD format.");
    if (from > to) return invalid("from must be on or before to.");
    const start = Date.parse(`${from}T00:00:00Z`);
    const days = Math.floor((Date.parse(`${to}T00:00:00Z`) - start) / 86400000) + 1;
    if (days > 366) return invalid("The range is at most 366 days.");
    let limit = 100;
    if (query.limit !== undefined) {
      limit = Number(query.limit);
      if (!Number.isInteger(limit) || limit < 1 || limit > 500)
        return invalid("limit must be between 1 and 500.");
    }
    const models = providers.flatMap((provider) =>
      provider.model_ids.map((id) => ({ id, provider })),
    );
    const rows: Json[] = [];
    let totalRuns = 0;
    let totalPrompt = 0;
    let totalCompletion = 0;
    let totalCredits = 0n;
    // Newest day first, as the server orders them.
    for (let day = days - 1; day >= 0; day--) {
      const label = new Date(start + day * 86400000).toISOString().slice(0, 10);
      models.forEach((model, index) => {
        if (query.model_id && query.model_id !== model.id) return;
        const runs = 3 + ((day + index) % 5);
        const prompt = runs * 1000;
        const completion = runs * 400;
        const input = microOf(model.provider.input_credits_per_1k ?? "0") ?? 0n;
        const output = microOf(model.provider.output_credits_per_1k ?? "0") ?? 0n;
        const multiplier = microOf(model.provider.credit_multiplier ?? "1") ?? 1000000n;
        const numerator = (input * BigInt(prompt) + output * BigInt(completion)) * multiplier;
        const denominator = 1000n * 1000000n;
        const credits = (numerator * 2n + denominator) / (2n * denominator);
        totalRuns += runs;
        totalPrompt += prompt;
        totalCompletion += completion;
        totalCredits += credits;
        rows.push({
          day: label,
          provider_id: model.provider.code,
          model_id: model.id,
          runs,
          prompt_tokens: prompt,
          completion_tokens: completion,
          credits: microString(credits),
        });
      });
    }
    return {
      status: 200,
      body: {
        items: rows.slice(0, limit),
        totals: {
          runs: totalRuns,
          prompt_tokens: totalPrompt,
          completion_tokens: totalCompletion,
          credits: microString(totalCredits),
        },
      },
    };
  };

  /**
   * Deterministic model discovery. Magic inputs drive the error paths, so the SPA can be
   * exercised without a real provider: key "sk-bad" is rejected (401 -> 502), "sk-timeout"
   * times out (504), "sk-many" returns more than the 1000-model cap, and an endpoint
   * containing "nodiscovery" has no model list (404 -> 502) or "blocked" is refused (422).
   */
  const discoverModels = (body: Json): FakeResponse => {
    const extra = rejectUnknown(body, [
      "kind",
      "endpoint",
      "api_version",
      "api_key",
      "provider_id",
    ]);
    if (extra) return extra;
    if (!["azure_openai", "openai", "anthropic", "mock"].includes(String(body.kind)))
      return invalid("kind is invalid.");
    const kind = String(body.kind);
    const endpoint = typeof body.endpoint === "string" ? body.endpoint : "";
    if (body.api_key !== undefined && typeof body.api_key !== "string")
      return invalid("api_key must be a string.");
    if (body.api_key && body.provider_id)
      return invalid("Send either api_key or provider_id, not both.");
    let key: string | undefined = typeof body.api_key === "string" ? body.api_key : undefined;
    if (body.provider_id !== undefined) {
      const stored = providers.find((p) => p.id === body.provider_id);
      if (!stored) return notFound("Provider");
      key = secrets.get(stored.id);
    }
    let host = "";
    if (endpoint) {
      try {
        const url = new URL(endpoint);
        host = url.hostname;
        if (url.protocol !== "https:" && !LOCAL_HOSTS.has(host))
          return invalid("The endpoint must use https.");
      } catch {
        return invalid("The endpoint is not a valid URL.");
      }
    } else {
      host = kind === "mock" ? "mock" : "api.openai.com";
    }
    if (endpoint.includes("blocked")) return invalid("The endpoint host is not allowed.");
    const local = LOCAL_HOSTS.has(host);
    if (kind !== "mock" && !key && !local)
      return invalid("An API key (or a saved provider) is required for this endpoint.");
    if (key === "sk-bad")
      return envelope(502, "UPSTREAM", "The provider rejected the API key (401 Unauthorized).");
    if (key === "sk-timeout")
      return envelope(504, "UPSTREAM_TIMEOUT", "The provider did not answer within 10 seconds.");
    if (endpoint.includes("nodiscovery"))
      return envelope(502, "UPSTREAM", "The provider does not offer a model list (404 Not Found).");
    const all = modelList(kind, endpoint, key);
    const truncated = all.length > 1000;
    const models = all.slice(0, 1000).map((id) => ({
      id,
      label: id,
      owned_by: id.includes("/") ? (id.split("/")[0] ?? null) : kind === "openai" ? "system" : null,
      created: "2025-01-15T00:00:00+00:00",
    }));
    record("ai_provider.discover_models", "ai_provider", "-", { host, kind });
    return { status: 200, body: { models, host, truncated } };
  };

  /** The overview's AI block: the newest active workspaces, sampled and capped. */
  const overviewAi = (days: number): OverviewAi => {
    const active = tenantRows
      .map((row, index) => ({ row, index }))
      .filter(({ row }) => row.tenant.status === "ACTIVE")
      .sort((a, b) => b.row.tenant.created_at.localeCompare(a.row.tenant.created_at));
    const sampled = active.slice(0, AI_TENANT_CAP);
    const usage = sampled.map(({ row, index }) => ({ row, ...seededUsage(index, days) }));
    const chat = mergeRows(
      usage.flatMap((u) => u.chat),
      (into, from) => {
        into.runs += from.runs;
        into.tokens += from.tokens;
        into.prompt_tokens += from.prompt_tokens;
        into.completion_tokens += from.completion_tokens;
      },
    );
    const evalRows = mergeRows(
      usage.flatMap((u) => u.eval),
      (into, from) => {
        into.runs += from.runs;
        into.tokens += from.tokens;
      },
    );
    const byModel = new Map<string, { model_id: string; runs: number; tokens: number }>();
    for (const row of chat) {
      const entry = byModel.get(row.model_id) ?? { model_id: row.model_id, runs: 0, tokens: 0 };
      entry.runs += row.runs;
      entry.tokens += row.tokens;
      byModel.set(row.model_id, entry);
    }
    const ranks: TenantUsageRank[] = usage
      .map((u) => ({
        tenant_id: u.row.tenant.id,
        name: u.row.tenant.name,
        runs: sum(u.chat.map((r) => r.runs)),
        tokens: sum(u.chat.map((r) => r.tokens)),
        eval_runs: sum(u.eval.map((r) => r.runs)),
        eval_tokens: sum(u.eval.map((r) => r.tokens)),
      }))
      .filter((rank) => rank.runs > 0 || rank.eval_runs > 0)
      .sort(
        (a, b) =>
          b.tokens + b.eval_tokens - (a.tokens + a.eval_tokens) ||
          b.runs + b.eval_runs - (a.runs + a.eval_runs) ||
          a.tenant_id.localeCompare(b.tenant_id),
      )
      .slice(0, 10);
    return {
      runs: sum(chat.map((r) => r.runs)),
      tokens: sum(chat.map((r) => r.tokens)),
      by_model: [...byModel.values()].sort((a, b) => b.tokens - a.tokens),
      by_provider_model: chat,
      eval: {
        runs: sum(evalRows.map((r) => r.runs)),
        tokens: sum(evalRows.map((r) => r.tokens)),
        by_provider_model: evalRows,
      },
      by_tenant: ranks,
      by_tenant_scope: "sampled",
      sampled_tenants: sampled.length,
      skipped_tenants: 0,
      capped: active.length > AI_TENANT_CAP,
    };
  };

  /** `GET /tenants/{id}/ai-usage`: zeros with `available: false` for a workspace not ready. */
  const tenantAiUsage = (
    row: { tenant: Tenant; entity_status: string },
    query: Record<string, string>,
  ): FakeResponse => {
    const days = Number(query.days ?? 30);
    if (!Number.isInteger(days) || days < 1 || days > 365)
      return invalid("days must be between 1 and 365.");
    const reason =
      row.tenant.status === "PROVISIONING"
        ? "workspace_provisioning"
        : row.tenant.status === "FAILED"
          ? "workspace_failed"
          : null;
    const usage = reason ? { chat: [], eval: [] } : seededUsage(tenantRows.indexOf(row), days);
    const body: TenantAiUsage = {
      tenant_id: row.tenant.id,
      range_days: days,
      runs: sum(usage.chat.map((r) => r.runs)),
      tokens: sum(usage.chat.map((r) => r.tokens)),
      prompt_tokens: sum(usage.chat.map((r) => r.prompt_tokens)),
      completion_tokens: sum(usage.chat.map((r) => r.completion_tokens)),
      by_provider_model: usage.chat,
      eval: {
        runs: sum(usage.eval.map((r) => r.runs)),
        tokens: sum(usage.eval.map((r) => r.tokens)),
        by_provider_model: usage.eval,
      },
      available: reason === null,
      unavailable_reason: reason,
    };
    return { status: 200, body };
  };

  const overview = (days: number): FakeResponse => {
    if (!Number.isInteger(days) || days < 1 || days > 365)
      return invalid("days must be between 1 and 365.");
    const cutoff = clock().getTime() - days * 86400000;
    const inRange = (isoString: string) => new Date(isoString).getTime() >= cutoff;
    const mrr = new Map<string, bigint>();
    for (const sub of subscriptions) {
      if (sub.status !== "ACTIVE" && sub.status !== "PAST_DUE") continue;
      const value = scaled(sub.amount);
      if (value === null) continue;
      const monthly = sub.interval === "YEAR" ? value / 12n : value;
      mrr.set(sub.currency, (mrr.get(sub.currency) ?? 0n) + monthly);
    }
    const countBy = (rows: { created_at: string }[]) => {
      const byDate = new Map<string, number>();
      for (let d = days - 1; d >= 0; d -= 1) {
        byDate.set(new Date(clock().getTime() - d * 86400000).toISOString().slice(0, 10), 0);
      }
      for (const row of rows) {
        const key = row.created_at.slice(0, 10);
        if (byDate.has(key)) byDate.set(key, (byDate.get(key) ?? 0) + 1);
      }
      return [...byDate.entries()].map(([date, count]) => ({ date, count }));
    };
    const countStatus = (status: SubscriptionDetail["status"]) =>
      subscriptions.filter((s) => s.status === status).length;
    return {
      status: 200,
      body: {
        range_days: days,
        tenants: {
          total: tenantRows.length,
          active: tenantRows.filter((r) => tenantStatus(r) === "ACTIVE").length,
          suspended: tenantRows.filter((r) => tenantStatus(r) === "SUSPENDED").length,
          new_in_range: tenantRows.filter((r) => inRange(r.tenant.created_at)).length,
        },
        users: {
          total: users.length,
          active: users.filter((u) => u.is_active).length,
          new_in_range: users.filter((u) => inRange(u.created_at)).length,
        },
        subscriptions: {
          trialing: countStatus("TRIALING"),
          active: countStatus("ACTIVE"),
          past_due: countStatus("PAST_DUE"),
          canceled: countStatus("CANCELED"),
        },
        mrr: [...mrr.entries()].map(([currency, amount]) => ({
          currency,
          amount: unscaled(amount),
        })),
        ai: overviewAi(days),
        series: {
          tenant_signups: countBy(tenantRows.map((r) => r.tenant)),
          user_signups: countBy(users),
        },
      },
    };
  };

  // ---- router ----------------------------------------------------------------
  const settingKeys = ["relay", "billing_service", "web_search", "mail_gateway"] as const;
  const settings = new Map<string, { value: Json; hint: string | null }>();
  const settingView = (key: string) => {
    const held = settings.get(key);
    return {
      key,
      value: held?.value ?? null,
      takes_secret: key !== "relay",
      has_secret: Boolean(held?.hint),
      secret_hint: held?.hint ?? null,
      updated_at: held ? clock().toISOString() : null,
    };
  };

  function route(
    method: string,
    path: string,
    query: Record<string, string>,
    body: Json,
  ): FakeResponse {
    const segments = path.split("/").filter(Boolean);
    const [a, b, c, d] = segments;

    if (method === "GET" && a === "me") return { status: 200, body: { subject, scopes } };

    if (a === "settings") {
      if (method === "GET") return { status: 200, body: { items: settingKeys.map(settingView) } };
      const key = settingKeys.find((known) => known === b);
      if (!key) return notFound("Setting");
      if (method === "DELETE") settings.delete(key);
      if (method === "PUT") {
        const secret = typeof body.secret === "string" ? body.secret : null;
        const held = settings.get(key);
        settings.set(key, {
          value: body.value as Json,
          hint: secret ? secret.slice(-4) : body.clear_secret ? null : (held?.hint ?? null),
        });
      }
      return { status: 200, body: settingView(key) };
    }
    if (method === "GET" && a === "metrics" && b === "overview")
      return overview(Number(query.days ?? 30));

    // tenants
    if (a === "tenants") {
      if (method === "GET" && !b) {
        const search = (query.search ?? "").toLowerCase();
        const rows = tenantRows
          .map(toTenant)
          .filter(
            (t) =>
              (!search || t.name.toLowerCase().includes(search)) &&
              (!query.status || t.status === query.status),
          );
        return paginate(rows, query);
      }
      const row = tenantRows.find((r) => r.tenant.id === b);
      if (!row) return notFound("Tenant");
      if (method === "GET" && !c) return { status: 200, body: toTenantDetail(row) };
      if (method === "GET" && c === "ai-usage" && !d) return tenantAiUsage(row, query);
      if (method === "POST" && (c === "suspend" || c === "reactivate") && !d) {
        const reason = requireReason(body);
        if (typeof reason !== "string") return reason;
        if (c === "suspend") {
          if (row.entity_status === "SUSPENDED") return conflict("Tenant is already suspended.");
          row.entity_status = "SUSPENDED";
        } else {
          if (row.entity_status !== "SUSPENDED") return conflict("Tenant is not suspended.");
          row.entity_status = "ACTIVE";
        }
        record(`tenant.${c}`, "tenant", row.tenant.id, { reason });
        return { status: 200, body: toTenantDetail(row) };
      }
      if (c === "subscription") {
        if (method === "PUT" && !d) {
          const extra = rejectUnknown(body, ["plan_id", "price_id", "status", "trial_ends_at"]);
          if (extra) return extra;
          const plan = plans.find((p) => p.id === body.plan_id);
          if (!plan || plan.status !== "ACTIVE")
            return invalid("plan_id must reference an active plan.");
          const price = plan.prices.find((p) => p.id === body.price_id);
          if (!price || price.status !== "ACTIVE")
            return invalid("price_id must be an active price of the plan.");
          if (!["TRIALING", "ACTIVE", "PAST_DUE"].includes(String(body.status)))
            return invalid("status is invalid.");
          const previous = liveSubscription(row.tenant.id);
          if (previous) {
            previous.status = "CANCELED";
            previous.canceled_at = iso();
          }
          const created = buildSubscription(
            row.tenant,
            plan,
            price,
            body.status as SubscriptionDetail["status"],
            0,
          );
          created.current_period_start = iso();
          created.current_period_end = daysAgo(-30);
          if (typeof body.trial_ends_at === "string") created.trial_ends_at = body.trial_ends_at;
          subscriptions.push(created);
          record("subscription.put", "tenant", row.tenant.id, {
            plan_id: plan.id,
            price_id: price.id,
            status: body.status,
          });
          return { status: 200, body: created };
        }
        if (method === "POST" && d === "cancel") {
          const extra = rejectUnknown(body, ["at_period_end"]);
          if (extra) return extra;
          if (typeof body.at_period_end !== "boolean")
            return invalid("at_period_end must be a boolean.");
          const live = liveSubscription(row.tenant.id);
          if (!live) return conflict("Tenant has no live subscription.");
          if (body.at_period_end) live.cancel_at_period_end = true;
          else {
            live.status = "CANCELED";
            live.canceled_at = iso();
          }
          live.updated_at = iso();
          record("subscription.cancel", "tenant", row.tenant.id, {
            at_period_end: body.at_period_end,
          });
          return { status: 200, body: live };
        }
      }
    }

    // users
    if (a === "users") {
      if (method === "GET" && !b) {
        const search = (query.search ?? "").toLowerCase();
        const rows = users.filter(
          (u) =>
            (!search ||
              `${u.first_name} ${u.last_name} ${u.email}`.toLowerCase().includes(search)) &&
            (query.is_active === undefined ||
              query.is_active === "" ||
              String(u.is_active) === query.is_active),
        );
        return paginate(rows, query);
      }
      const user = users.find((u) => u.id === b);
      if (!user) return notFound("User");
      if (method === "GET" && !c) return { status: 200, body: toUserDetail(user) };
      if (c === "credits" && method === "GET") {
        const ledger = ledgerFor(user);
        const limit = Number(query.limit ?? 25);
        if (!Number.isInteger(limit) || limit < 1 || limit > 200)
          return invalid("limit must be between 1 and 200.");
        const offset = query.cursor ? Number(Buffer.from(query.cursor, "base64url")) : 0;
        if (!Number.isInteger(offset) || offset < 0) return invalid("Invalid cursor.");
        const next = offset + limit < ledger.entries.length ? offset + limit : null;
        return {
          status: 200,
          body: {
            balance: microString(ledger.balance),
            unit: "credits",
            enforced: true,
            recent: ledger.entries.slice(offset, offset + limit),
            next_cursor: next === null ? null : Buffer.from(String(next)).toString("base64url"),
          },
        };
      }
      if (c === "credits" && method === "POST") {
        const extra = rejectUnknown(body, ["amount", "memo"]);
        if (extra) return extra;
        const amount = typeof body.amount === "string" ? microOf(body.amount, true) : null;
        if (amount === null)
          return invalid("amount must be a decimal string with at most 6 decimal places.");
        if (amount === 0n) return invalid("amount cannot be zero.");
        if (typeof body.memo !== "string" || body.memo.trim() === "")
          return invalid("memo is required.");
        const ledger = ledgerFor(user);
        ledger.balance += amount;
        ledger.entries.unshift({
          id: nextId(8),
          at: iso(),
          kind: amount > 0n ? "GRANT" : "ADJUST",
          amount: microString(amount),
          balance_after: microString(ledger.balance),
          memo: body.memo.trim(),
        });
        record("user.credits.adjust", "user", user.id, {
          amount: microString(amount),
          memo: body.memo.trim(),
        });
        return { status: 200, body: { balance: microString(ledger.balance) } };
      }
      if (method === "POST" && (c === "deactivate" || c === "activate")) {
        const reason = requireReason(body);
        if (typeof reason !== "string") return reason;
        if (c === "deactivate") {
          if (user.id === subject)
            return conflict("Platform operators cannot deactivate themselves.");
          user.is_active = false;
        } else user.is_active = true;
        record(`user.${c}`, "user", user.id, { reason });
        const { memberships: _ignored, ...plain } = toUserDetail(user);
        return { status: 200, body: plain };
      }
    }

    // plans and prices
    if (a === "plans") {
      if (method === "GET" && !b) {
        const includeArchived = query.include_archived === "true";
        return {
          status: 200,
          body: { items: plans.filter((p) => includeArchived || p.status === "ACTIVE") },
        };
      }
      if (method === "POST" && !b) {
        const extra = rejectUnknown(body, ["code", "name", "description"]);
        if (extra) return extra;
        if (typeof body.code !== "string" || !/^[a-z0-9][a-z0-9_-]{1,62}$/.test(body.code))
          return invalid("code is invalid.");
        if (typeof body.name !== "string" || !body.name.trim()) return invalid("name is required.");
        if (plans.some((p) => p.code === body.code))
          return conflict("A plan with this code already exists.");
        const plan = addPlan(
          body.code,
          body.name,
          typeof body.description === "string" ? body.description : "",
        );
        plan.created_at = plan.updated_at = iso();
        record("plan.create", "plan", plan.id, { code: plan.code });
        return { status: 201, body: plan };
      }
      const plan = plans.find((p) => p.id === b);
      if (!plan) return notFound("Plan");
      if (method === "PATCH" && !c) {
        const extra = rejectUnknown(body, ["name", "description"]);
        if (extra) return extra;
        if (typeof body.name === "string") {
          if (!body.name.trim()) return invalid("name cannot be empty.");
          plan.name = body.name;
        }
        if (typeof body.description === "string") plan.description = body.description;
        plan.updated_at = iso();
        record("plan.update", "plan", plan.id, body);
        return { status: 200, body: plan };
      }
      if (method === "POST" && c === "archive") {
        if (subscriptions.some((s) => s.plan_id === plan.id && s.status !== "CANCELED")) {
          return conflict("Plan is used by a live subscription.");
        }
        plan.status = "ARCHIVED";
        plan.updated_at = iso();
        record("plan.archive", "plan", plan.id, {});
        return { status: 200, body: plan };
      }
      if (method === "POST" && c === "prices") {
        const extra = rejectUnknown(body, ["currency", "interval", "amount"]);
        if (extra) return extra;
        if (typeof body.currency !== "string" || !/^[A-Z]{3}$/.test(body.currency))
          return invalid("currency must be an ISO 4217 code.");
        if (body.interval !== "MONTH" && body.interval !== "YEAR")
          return invalid("interval must be MONTH or YEAR.");
        const value = typeof body.amount === "string" ? scaled(body.amount) : null;
        if (value === null)
          return invalid("amount must be a decimal string with at most 4 decimal places.");
        if (value <= 0n) return invalid("amount must be greater than zero.");
        if (plan.status !== "ACTIVE") return conflict("Plan is archived.");
        if (
          plan.prices.some(
            (p) =>
              p.status === "ACTIVE" && p.currency === body.currency && p.interval === body.interval,
          )
        ) {
          return conflict("An active price already exists for this currency and interval.");
        }
        const price = addPrice(plan, body.currency, body.interval, unscaled(value));
        price.created_at = iso();
        record("price.create", "plan", plan.id, {
          currency: price.currency,
          interval: price.interval,
          amount: price.amount,
        });
        return { status: 201, body: price };
      }
    }
    if (a === "prices" && method === "POST" && c === "archive") {
      const price = plans.flatMap((p) => p.prices).find((p) => p.id === b);
      if (!price) return notFound("Price");
      price.status = "ARCHIVED";
      record("price.archive", "price", price.id, {});
      return { status: 200, body: price };
    }

    // subscriptions
    if (a === "subscriptions" && method === "GET" && !b) {
      const rows = subscriptions
        .filter(
          (s) =>
            (!query.status || s.status === query.status) &&
            (!query.tenant_id || s.tenant_id === query.tenant_id),
        )
        .sort((x, y) => y.created_at.localeCompare(x.created_at));
      return paginate(rows, query);
    }

    // ai presets and model discovery
    if (a === "ai" && b === "presets" && method === "GET" && !c)
      return { status: 200, body: { items: PRESETS.map((preset) => ({ ...preset })) } };
    if (a === "ai" && b === "models" && c === "discover" && method === "POST")
      return discoverModels(body);

    // ai providers
    if (a === "ai" && b === "providers") {
      if (method === "GET" && !c)
        return { status: 200, body: { items: providers.map(providerBody) } };
      if (method === "POST" && !c) {
        const extra = rejectUnknown(body, [
          "code",
          "kind",
          "label",
          "endpoint",
          "deployment",
          "api_version",
          "model_ids",
          "api_key",
          "wire_api",
          "preset",
          "max_output_tokens",
          "context_window",
          "capabilities",
          "input_credits_per_1k",
          "output_credits_per_1k",
          "credit_multiplier",
        ]);
        if (extra) return extra;
        const wireProblem = wireApiProblem(body, String(body.kind));
        if (wireProblem) return wireProblem;
        const priceProblem = pricingProblem(body);
        if (priceProblem) return priceProblem;
        const limitProblem = limitsProblem(body);
        if (limitProblem) return limitProblem;
        if (typeof body.code !== "string" || !body.code.trim()) return invalid("code is required.");
        if (!["azure_openai", "openai", "anthropic", "mock"].includes(String(body.kind)))
          return invalid("kind is invalid.");
        if (typeof body.label !== "string" || !body.label.trim())
          return invalid("label is required.");
        if (!Array.isArray(body.model_ids)) return invalid("model_ids is required.");
        if (providers.some((p) => p.code === body.code))
          return conflict("A provider with this code already exists.");
        const provider = addProvider(
          {
            code: body.code,
            kind: body.kind as Provider["kind"],
            label: body.label,
            endpoint: (body.endpoint as string | undefined) ?? null,
            deployment: (body.deployment as string | undefined) ?? null,
            api_version: (body.api_version as string | undefined) ?? null,
            model_ids: body.model_ids as string[],
            wire_api: (body.wire_api as Provider["wire_api"] | undefined) ?? "chat_completions",
            preset: typeof body.preset === "string" ? body.preset : null,
            max_output_tokens: (body.max_output_tokens as number | undefined) ?? null,
            context_window: (body.context_window as number | undefined) ?? null,
            capabilities: (body.capabilities as Provider["capabilities"] | undefined) ?? {},
            ...pricingFields(body),
            created_at: iso(),
            updated_at: iso(),
          },
          typeof body.api_key === "string" && body.api_key ? body.api_key : undefined,
        );
        record("ai_provider.create", "ai_provider", provider.id, body);
        return { status: 201, body: providerBody(provider) };
      }
      const provider = providers.find((p) => p.id === c);
      if (!provider) return notFound("Provider");
      if (method === "PATCH" && !d) {
        const extra = rejectUnknown(body, [
          "label",
          "endpoint",
          "deployment",
          "api_version",
          "model_ids",
          "api_key",
          "enabled",
          "wire_api",
          "preset",
          "max_output_tokens",
          "context_window",
          "capabilities",
          "input_credits_per_1k",
          "output_credits_per_1k",
          "credit_multiplier",
        ]);
        if (extra) return extra;
        const wireProblem = wireApiProblem(body, provider.kind);
        if (wireProblem) return wireProblem;
        const priceProblem = pricingProblem(body);
        if (priceProblem) return priceProblem;
        const limitProblem = limitsProblem(body, provider);
        if (limitProblem) return limitProblem;
        if ("api_key" in body && (typeof body.api_key !== "string" || body.api_key === "")) {
          return invalid("api_key must be a non-empty string. Delete the provider to remove it.");
        }
        if (body.enabled === false && provider.is_default)
          return conflict("The default provider cannot be disabled.");
        for (const key of [
          "label",
          "endpoint",
          "deployment",
          "api_version",
          "model_ids",
          "enabled",
          "wire_api",
          "preset",
          "max_output_tokens",
          "context_window",
          "capabilities",
        ] as const) {
          if (key in body) (provider as unknown as Json)[key] = body[key];
        }
        Object.assign(provider, pricingFields(body));
        if (typeof body.api_key === "string") {
          secrets.set(provider.id, body.api_key);
          provider.has_secret = true;
          provider.secret_hint = body.api_key.slice(-4);
        }
        provider.updated_at = iso();
        record("ai_provider.update", "ai_provider", provider.id, body);
        return { status: 200, body: providerBody(provider) };
      }
      if (method === "POST" && d === "set-default") {
        if (!provider.enabled)
          return conflict("The provider must be enabled to become the default.");
        for (const other of providers) other.is_default = other.id === provider.id;
        record("ai_provider.set_default", "ai_provider", provider.id, {});
        return { status: 200, body: providerBody(provider) };
      }
      if (method === "POST" && d === "test") {
        const ok = provider.kind === "mock" || provider.has_secret;
        return {
          status: 200,
          body: {
            ok,
            latency_ms: ok ? 184 : 12,
            detail: ok
              ? "Completion returned in 184 ms."
              : "No API key is stored for this provider.",
          },
        };
      }
      if (method === "DELETE" && !d) {
        if (provider.is_default) return conflict("The default provider cannot be deleted.");
        providers.splice(providers.indexOf(provider), 1);
        secrets.delete(provider.id);
        record("ai_provider.delete", "ai_provider", provider.id, {});
        return { status: 204 };
      }
    }

    // ai usage
    if (a === "ai-usage" && method === "GET" && !b) return aiUsage(query);

    // audit
    if (a === "audit" && method === "GET") {
      const rows = audit.filter(
        (e) =>
          (!query.actor || e.actor_id === query.actor) &&
          (!query.action || e.action.includes(query.action)),
      );
      return paginate(rows, query);
    }

    return notFound("Route");
  }

  /** Handle one request. `bearer` is the raw token or null; `target` may carry a query string. */
  function handle(
    method: string,
    target: string,
    body: unknown,
    bearer: string | null,
  ): FakeResponse {
    const url = new URL(target, "http://fake.local");
    const query = Object.fromEntries(url.searchParams.entries());
    const prefix = "/api/v2/admin";
    if (!url.pathname.startsWith(`${prefix}/`)) return notFound("Route");
    const path = url.pathname.slice(prefix.length);
    calls.push({ method, path, query, body });
    if (!bearer) return envelope(401, "UNAUTHENTICATED", "Missing or invalid bearer token.");
    if (revokedTokens.has(bearer)) return envelope(401, "UNAUTHENTICATED", "token revoked");
    if (!scopes.includes("platform:admin"))
      return envelope(403, "FORBIDDEN", "The platform:admin scope is required.");
    if (method.toUpperCase() === "POST" && path === "/session/revoke") {
      revokedTokens.add(bearer);
      return { status: 204 };
    }
    const payload = body && typeof body === "object" && !Array.isArray(body) ? (body as Json) : {};
    return route(method.toUpperCase(), path, query, payload);
  }

  return {
    handle,
    calls,
    subject,
    revokedTokens,
    /** The stored secret for a provider. Tests use it to prove the UI never shows it. */
    secretFor: (id: string) => secrets.get(id),
    state: { plans, providers, audit, users, subscriptions, tenants: tenantRows, ledgers },
  };
}

export type FakeBackend = ReturnType<typeof createFakeBackend>;

/** Build a `fetch` that serves the fake backend. Requests outside the API base return 404. */
export function fakeFetch(backend: FakeBackend, apiBase = "http://localhost:8101"): typeof fetch {
  return (async (input: RequestInfo | URL, init?: RequestInit) => {
    const url =
      typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
    const method = (init?.method ?? "GET").toUpperCase();
    const headers = new Headers(init?.headers);
    const auth = headers.get("authorization");
    const bearer = auth?.startsWith("Bearer ") ? auth.slice(7) : null;
    const target = url.startsWith(apiBase) ? url.slice(apiBase.length) : url;
    let body: unknown;
    if (typeof init?.body === "string" && init.body) body = JSON.parse(init.body);
    const result = backend.handle(method, target, body, bearer);
    return new Response(result.status === 204 ? null : JSON.stringify(result.body ?? null), {
      status: result.status,
      headers: { "content-type": "application/json" },
    });
  }) as typeof fetch;
}
