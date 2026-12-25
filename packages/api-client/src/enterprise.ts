//! Enterprise controls: the calls of `/api/v2/workspace/*` and the words their
//! screens share. The owner of the workspace only; the duty report is also open
//! to people who may read the audit log.

import { ApiError } from "./errors";
import { unwrapV2Read } from "./finance-v2";
import { apiFetch, requestJson } from "./http";
import type { CallOptions } from "./http";

const ROOT = "/api/v2/workspace";

export type Capability =
  | "organization:manage"
  | "entity:manage"
  | "party:read"
  | "party:write"
  | "invoice:draft"
  | "invoice:issue"
  | "invoice:correct"
  | "bill:draft"
  | "bill:approve"
  | "bill:post"
  | "payment:record"
  | "payment:prepare"
  | "payment:approve"
  | "payment:release"
  | "payment:reconcile"
  | "bank:import"
  | "bank:match"
  | "journal:post"
  | "journal:adjust"
  | "period:close"
  | "period:reopen"
  | "evidence:read"
  | "evidence:manage"
  | "policy:manage"
  | "report:export"
  | "audit:read"
  | "payroll:read"
  | "payroll:prepare"
  | "payroll:approve"
  | "payroll:manage";

/** What each capability lets somebody do, as a person would say it. */
export const CAPABILITY_LABELS: Readonly<Record<Capability, string>> = {
  "organization:manage": "Manage the organization",
  "entity:manage": "Change company settings",
  "party:read": "See customers and vendors",
  "party:write": "Add and change customers and vendors",
  "invoice:draft": "Draft invoices",
  "invoice:issue": "Issue invoices",
  "invoice:correct": "Correct and void invoices",
  "bill:draft": "Enter bills",
  "bill:approve": "Approve bills",
  "bill:post": "Post bills to the books",
  "payment:record": "Record payments and receipts",
  "payment:prepare": "Prepare payments",
  "payment:approve": "Approve payments",
  "payment:release": "Release payments",
  "payment:reconcile": "Reconcile payments",
  "bank:import": "Import bank statements",
  "bank:match": "Match bank lines",
  "journal:post": "Post journal entries",
  "journal:adjust": "Post adjustments",
  "period:close": "Close periods",
  "period:reopen": "Reopen periods",
  "evidence:read": "See documents",
  "evidence:manage": "Upload and manage documents",
  "policy:manage": "Change approval and AI rules",
  "report:export": "See and export reports",
  "audit:read": "Read the audit log",
  "payroll:read": "See what people are paid",
  "payroll:prepare": "Prepare payroll",
  "payroll:approve": "Approve and post payroll",
  "payroll:manage": "Manage employees and payroll settings",
};

/** The words for a capability; one a newer server added is shown as it is. */
export const capabilityLabel = (capability: string): string =>
  Object.hasOwn(CAPABILITY_LABELS, capability)
    ? CAPABILITY_LABELS[capability as Capability]
    : capability;

/** Access that has no capability of its own. */
export type ExtraScope = "tax:read" | "tax:write" | "copilot:write";

export const EXTRA_SCOPE_LABELS: Readonly<Record<ExtraScope, string>> = {
  "tax:read": "See tax work",
  "tax:write": "Prepare tax work",
  "copilot:write": "Use Copilot",
};

// --- roles -------------------------------------------------------------------

export interface CustomRoleInput {
  name: string;
  description?: string | null;
  capabilities: string[];
  extra_scopes?: string[];
}

export interface CustomRole {
  id: string;
  name: string;
  description: string | null;
  capabilities: string[];
  extra_scopes: string[];
  version: number;
}

export type FirmCustomRole = Pick<
  CustomRole,
  "id" | "name" | "description" | "capabilities"
>;

export interface WorkspaceRoles {
  built_in: { role: string; capabilities: string[] }[];
  /** `people` is how many hold the role now. */
  custom: (CustomRole & { people: number })[];
  /** What a custom role may be given. */
  capabilities: string[];
  extra_scopes: string[];
}

// --- duty conflicts ----------------------------------------------------------

export interface DutyRule {
  code: string;
  /** Why it matters, in words. */
  reason: string;
  capabilities: string[];
}

export interface DutyConflictPerson {
  membership_id: string;
  /** `null` for an API key. */
  user_id: string | null;
  api_key_id: string | null;
  label: string | null;
  /** A built-in role, `CUSTOM` or `API_KEY`. */
  role: string;
  role_name: string | null;
  conflicts: DutyRule[];
}

export interface DutyConflictReport {
  /** How many people and keys were looked at. */
  checked: number;
  people: DutyConflictPerson[];
  rules: DutyRule[];
}

// --- exports -----------------------------------------------------------------

export type ExportKind = "audit" | "workspace";
export type ExportStatus =
  | "queued"
  | "running"
  | "ready"
  | "failed"
  | "expired";

export interface ExportFile {
  name: string;
  bytes: number;
  sha256: string;
}

export interface WorkspaceExport {
  id: string;
  kind: ExportKind;
  /** `YYYY-MM-DD`; only for the audit log. */
  from: string | null;
  to: string | null;
  status: ExportStatus;
  /** Empty until the export is ready. */
  files: ExportFile[];
  failure: string | null;
  requested_by: string;
  requested_at: string;
  ready_at: string | null;
  expires_at: string | null;
}

/** Whether to ask again soon: the worker is still preparing it. */
export const exportPending = (item: Pick<WorkspaceExport, "status">): boolean =>
  item.status === "queued" || item.status === "running";

// --- API keys ----------------------------------------------------------------

export interface ApiKey {
  id: string;
  name: string;
  /** The first characters, to tell keys apart. */
  prefix: string;
  capabilities: string[];
  created_by: string;
  created_at: string;
  expires_at: string;
  last_used_at: string | null;
  revoked_at: string | null;
  status: "active" | "expired" | "revoked";
}

export interface NewApiKey {
  name: string;
  capabilities: string[];
  /** 1 to 365; 90 when left out. */
  expires_in_days?: number;
}

// --- webhooks ----------------------------------------------------------------

export interface Webhook {
  id: string;
  url: string;
  description: string | null;
  events: string[];
  status: "active" | "paused";
  version: number;
  /** Events given up on that are still in the log. */
  undelivered: number;
  created_at: string;
}

export interface WebhookChange {
  expected_version: number;
  url?: string;
  description?: string;
  events?: string[];
  paused?: boolean;
}

export type DeliveryState = "pending" | "delivered" | "dead";

export interface WebhookDelivery {
  id: string;
  endpoint_id: string;
  url: string;
  event: string;
  state: DeliveryState;
  attempts: number;
  next_attempt_at: string | null;
  created_at: string;
  finished_at: string | null;
  last_attempt_at: string | null;
  last_status: number | null;
  last_error: string | null;
}

export interface WebhookAttempt {
  at: string;
  status: number | null;
  error: string | null;
  took_ms: number;
}

/** What a receiver is sent. Ids only: read the rest with an API key. */
export interface WebhookEvent {
  /** The same on every attempt; use it to ignore repeats. */
  id: string;
  event: string;
  occurred_at: string;
  workspace_id: string;
  entity_id: string;
  operation: string;
  resources: { kind: string; id: string }[];
}

export const DELIVERY_STATE_LABELS: Readonly<Record<DeliveryState, string>> = {
  pending: "Waiting",
  delivered: "Delivered",
  dead: "Not delivered",
};

/** Refusal codes a screen can say something about. */
export const ENTERPRISE_REFUSALS = {
  /** This capability is never given this way. */
  capabilityNotGrantable: "CAPABILITY_NOT_GRANTABLE",
  /** The owner does not hold it themselves. */
  capabilityNotHeld: "CAPABILITY_NOT_HELD",
  /** The server cannot keep a signing secret. */
  secretsKeyUnavailable: "SECRETS_KEY_UNAVAILABLE",
} as const;

// --- calls -------------------------------------------------------------------

const seg = encodeURIComponent;
const firmClient = (firm: string, tenant: string): string =>
  `/api/v2/firm/firms/${seg(firm)}/clients/${seg(tenant)}`;

const post = (body?: unknown): RequestInit => ({
  method: "POST",
  ...(body === undefined ? {} : { body: JSON.stringify(body) }),
});

async function call<T>(
  path: string,
  init: RequestInit,
  options: CallOptions,
): Promise<T> {
  return unwrapV2Read<T>(await requestJson(`${ROOT}${path}`, init, options));
}

export const enterpriseApi = {
  roles: (options: CallOptions = {}) =>
    call<WorkspaceRoles>("/roles", {}, options),
  createRole: async (
    role: CustomRoleInput,
    options: CallOptions = {},
  ): Promise<CustomRole> =>
    (await call<{ role: CustomRole }>("/roles", post(role), options)).role,
  /** Replaces the whole role, for everybody who holds it. */
  updateRole: (
    id: string,
    expectedVersion: number,
    role: CustomRoleInput,
    options: CallOptions = {},
  ) =>
    call<{ role: CustomRole; people: number }>(
      `/roles/${seg(id)}`,
      post({ expected_version: expectedVersion, role }),
      options,
    ),
  /** Refused (409) while somebody holds the role or an invitation offers it. */
  archiveRole: (
    id: string,
    expectedVersion: number,
    options: CallOptions = {},
  ) =>
    call<{ archived: string }>(
      `/roles/${seg(id)}/archive`,
      post({ expected_version: expectedVersion }),
      options,
    ),

  /** Give a member a role the workspace defined. */
  giveRole: (
    membership: string,
    expectedVersion: number,
    role: string,
    options: CallOptions = {},
  ) =>
    requestJson<unknown>(
      `/api/v2/finance/identity/members/${seg(membership)}/role`,
      post({ expected_version: expectedVersion, custom_role_id: role }),
      options,
    ),
  /** An invitation that brings a role the workspace defined. `token` is given
   * once. */
  inviteWithRole: async (
    input: { custom_role_id: string; note?: string; ttl_hours?: number },
    options: CallOptions = {},
  ): Promise<{ link: Record<string, unknown>; token: string }> =>
    unwrapV2Read(
      await requestJson(
        "/api/v2/finance/identity/invite-links",
        post(input),
        options,
      ),
    ),
  /** A client's own roles that a firm's people may hold there: none can do more
   * than the firm's highest role. Partners and managers of the firm. */
  firmRoles: async (
    firm: string,
    tenant: string,
    options: CallOptions = {},
  ): Promise<FirmCustomRole[]> =>
    (
      await requestJson<{ roles: FirmCustomRole[] }>(
        `${firmClient(firm, tenant)}/roles`,
        {},
        options,
      )
    ).roles,
  /** Put a firm member on a client with one of {@link enterpriseApi.firmRoles}. */
  assignFirmRole: async (
    firm: string,
    tenant: string,
    user: string,
    role: string,
    options: CallOptions = {},
  ): Promise<void> => {
    const { release } = await apiFetch(
      `${firmClient(firm, tenant)}/assignments/${seg(user)}`,
      { method: "PUT", body: JSON.stringify({ custom_role_id: role }) },
      options,
    );
    release();
  },

  dutyConflicts: (options: CallOptions = {}) =>
    call<DutyConflictReport>("/duty-conflicts", {}, options),

  exports: (options: CallOptions = {}) =>
    call<{ items: WorkspaceExport[]; keep_days: number }>(
      "/exports",
      {},
      options,
    ),
  /** One at a time (409). Dates are for the audit log only. */
  requestExport: async (
    input: { kind: ExportKind; from?: string; to?: string },
    options: CallOptions = {},
  ): Promise<WorkspaceExport> =>
    (await call<{ export: WorkspaceExport }>("/exports", post(input), options))
      .export,
  /** One prepared file. Each download is written to the audit log. */
  downloadExport: async (
    id: string,
    file: string,
    options: CallOptions = {},
  ): Promise<Blob> => {
    const { response, release } = await apiFetch(
      `${ROOT}/exports/${seg(id)}/files/${seg(file)}`,
      {},
      options,
    );
    try {
      return await response.blob();
    } finally {
      release();
    }
  },

  apiKeys: (options: CallOptions = {}) =>
    call<{ items: ApiKey[]; capabilities: string[]; max_days: number }>(
      "/api-keys",
      {},
      options,
    ),
  /** `key` is shown once; the server keeps only its hash. */
  createApiKey: (input: NewApiKey, options: CallOptions = {}) =>
    call<{ api_key: ApiKey; key: string }>("/api-keys", post(input), options),
  revokeApiKey: (id: string, options: CallOptions = {}) =>
    call<{ revoked: string }>(`/api-keys/${seg(id)}/revoke`, post(), options),

  webhooks: (options: CallOptions = {}) =>
    call<{ items: Webhook[]; events: { name: string; words: string }[] }>(
      "/webhooks",
      {},
      options,
    ),
  /** `secret` signs every request and is shown once. */
  addWebhook: (
    input: { url: string; description?: string | null; events: string[] },
    options: CallOptions = {},
  ) =>
    call<{ webhook: Webhook; secret: string }>(
      "/webhooks",
      post(input),
      options,
    ),
  changeWebhook: async (
    id: string,
    change: WebhookChange,
    options: CallOptions = {},
  ): Promise<Webhook> =>
    (
      await call<{ webhook: Webhook }>(
        `/webhooks/${seg(id)}`,
        post(change),
        options,
      )
    ).webhook,
  removeWebhook: (id: string, options: CallOptions = {}) =>
    call<{ removed: string }>(`/webhooks/${seg(id)}/remove`, post(), options),
  /** Queues a `webhook.test` event. */
  testWebhook: (id: string, options: CallOptions = {}) =>
    call<{ delivery_id: string }>(`/webhooks/${seg(id)}/test`, post(), options),

  deliveries: (
    filter: {
      webhook_id?: string;
      state?: DeliveryState;
      limit?: number;
      cursor?: string | null;
    } = {},
    options: CallOptions = {},
  ) => {
    const query = new URLSearchParams();
    for (const [name, value] of Object.entries(filter))
      if (value !== undefined && value !== null) query.set(name, String(value));
    const suffix = query.toString();
    return call<{ items: WebhookDelivery[]; next_cursor: string | null }>(
      `/webhook-deliveries${suffix ? `?${suffix}` : ""}`,
      {},
      options,
    );
  },
  /** One delivery with every attempt, oldest first. */
  delivery: (id: string, options: CallOptions = {}) =>
    call<WebhookDelivery & { log: WebhookAttempt[] }>(
      `/webhook-deliveries/${seg(id)}`,
      {},
      options,
    ),
  /** Sends an undelivered event again. */
  resendDelivery: (id: string, options: CallOptions = {}) =>
    call<{ queued: string }>(
      `/webhook-deliveries/${seg(id)}/resend`,
      post(),
      options,
    ),
};

/** The refusal behind an error, when it is one of {@link ENTERPRISE_REFUSALS}. */
export function enterpriseRefusal(
  error: unknown,
): keyof typeof ENTERPRISE_REFUSALS | null {
  if (!(error instanceof ApiError)) return null;
  const found = Object.entries(ENTERPRISE_REFUSALS).find(
    ([, code]) => code === error.code,
  );
  return (found?.[0] as keyof typeof ENTERPRISE_REFUSALS | undefined) ?? null;
}
