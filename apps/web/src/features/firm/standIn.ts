//! A stand-in for the firm routes: a small world of firms, clients and people,
//! answered the way `/api/v2/firm/*` and `/auth/tenants` answer, with every
//! call recorded. The tests serve the firm screens from it. Not shipped: only
//! test files import it.

import type {
  Firm,
  FirmAssignment,
  FirmClient,
  FirmClientSummary,
  FirmMember,
  TenantMapping,
  WorkspaceFirm,
} from "@finops/api-client";

export const OPEN_TENANT = "tenant-open";

export interface Call {
  method: string;
  path: string;
  body: Record<string, unknown> | null;
}

export interface World {
  firms: Firm[];
  /** By firm id. */
  clients: Record<string, FirmClient[]>;
  members: Record<string, FirmMember[]>;
  /** By `firm/tenant`. */
  assignments: Record<string, FirmAssignment[]>;
  /** By workspace id. */
  workspaceFirms: Record<string, WorkspaceFirm[]>;
  tenants: TenantMapping[];
  /** By token: the firm a CLIENT link names. */
  clientLinks: Record<string, { id: string; name: string }>;
  /** By token: the firm a MEMBER link brings a person into. */
  memberLinks: Record<string, { id: string; name: string; firm_role: string }>;
  /** A status and body to answer instead, by `METHOD path`. Used once unless
   * `sticky`. */
  failures: Record<string, { status: number; message?: string; sticky?: boolean }>;
  calls: Call[];
}

export const json = (data: unknown, status = 200): Response =>
  new Response(JSON.stringify(data), { status, headers: { "content-type": "application/json" } });

const CODES: Record<number, string> = {
  400: "BAD_USER_INPUT",
  403: "FORBIDDEN",
  404: "NOT_FOUND",
  409: "CONFLICT",
  500: "INTERNAL_ERROR",
};

export const refusal = (status: number, message = "refused"): Response =>
  json({ error: { code: CODES[status] ?? "ERROR", message } }, status);

export const summary = (over: Partial<FirmClientSummary> = {}): FirmClientSummary => ({
  needs_you: 0,
  bank_lines_to_review: 0,
  receivables_overdue_count: 0,
  receivables_overdue_total: "0.0000",
  payables_overdue_count: 0,
  payables_overdue_total: "0.0000",
  currency: "INR",
  close_state: null,
  refreshed_at: "2026-12-25T06:30:00Z",
  ...over,
});

export const client = (over: Partial<FirmClient> & { tenant_id: string }): FirmClient => ({
  name: over.tenant_id,
  highest_role: "FINANCE_MANAGER",
  attached_at: "2026-12-01T00:00:00Z",
  your_role: null,
  people: 0,
  summary: null,
  ...over,
});

export const member = (over: Partial<FirmMember> & { user_id: string }): FirmMember => ({
  firm_role: "STAFF",
  label: null,
  created_at: "2026-12-01T00:00:00Z",
  you: false,
  clients: 0,
  ...over,
});

export function emptyWorld(): World {
  return {
    firms: [],
    clients: {},
    members: {},
    assignments: {},
    workspaceFirms: {},
    tenants: [{ tenant_id: OPEN_TENANT, name: "Open books", role: "COMPANY_OWNER" }],
    clientLinks: {},
    memberLinks: {},
    failures: {},
    calls: [],
  };
}

const NO_CONTENT = (): Response => new Response(null, { status: 204 });

function answer(world: World, method: string, path: string, body: Call["body"]): Response {
  if (path === "/auth/tenants") {
    return json({ tenant_mappings: world.tenants, active_tenant_context: OPEN_TENANT });
  }
  const root = "/api/v2/firm";
  if (!path.startsWith(root)) return refusal(404, `no handler for ${path}`);
  const parts = path
    .slice(root.length + 1)
    .split("/")
    .map(decodeURIComponent);

  if (parts[0] === "firms" && parts.length === 1) {
    if (method === "GET") return json({ firms: world.firms });
    const created: Firm = {
      id: `firm-${world.firms.length + 1}`,
      name: String(body?.name).trim(),
      firm_role: "PARTNER",
      clients: 0,
    };
    world.firms.push(created);
    return json({ id: created.id, name: created.name, firm_role: "PARTNER" }, 201);
  }

  if (parts[0] === "member-links" && parts[2] === "accept") {
    const joined = world.memberLinks[parts[1] ?? ""];
    if (!joined) return refusal(403, "Workspace access denied");
    delete world.memberLinks[parts[1] ?? ""];
    world.firms.push({ ...joined, clients: 0 } as Firm);
    return json(joined);
  }

  if (parts[0] === "client-links") {
    const firm = world.clientLinks[parts[1] ?? ""];
    if (!firm) return refusal(403, "Workspace access denied");
    if (parts.length === 2) return json(firm);
    delete world.clientLinks[parts[1] ?? ""];
    return json(
      { firm_id: firm.id, tenant_id: body?.tenant_id, highest_role: body?.highest_role },
      201,
    );
  }

  if (parts[0] === "workspaces" && parts[2] === "firms") {
    const attached = world.workspaceFirms[parts[1] ?? ""];
    return attached ? json({ firms: attached }) : refusal(403, "Workspace access denied");
  }

  const firm = parts[1] ?? "";
  if (parts[0] !== "firms" || !world.firms.some((known) => known.id === firm)) {
    return refusal(404, "Workspace not found");
  }
  const clients = (world.clients[firm] ??= []);
  const members = (world.members[firm] ??= []);

  if (parts[2] === "clients" && parts.length === 3) {
    if (method === "GET") return json({ clients });
    const tenant = String(body?.tenant_id);
    const mapping = world.tenants.find((known) => known.tenant_id === tenant);
    clients.push(
      client({ tenant_id: tenant, name: mapping?.name ?? tenant, your_role: "COMPANY_OWNER" }),
    );
    return json({ firm_id: firm, tenant_id: tenant, highest_role: "FINANCE_MANAGER" }, 201);
  }

  if (parts[2] === "clients") {
    const tenant = parts[3] ?? "";
    const row = clients.find((known) => known.tenant_id === tenant);
    const key = `${firm}/${tenant}`;
    const people = (world.assignments[key] ??= []);
    if (parts.length === 4) {
      if (!row) return refusal(404, "Workspace not found");
      if (method === "DELETE") {
        world.clients[firm] = clients.filter((known) => known !== row);
        const attached = world.workspaceFirms[tenant];
        if (attached) {
          world.workspaceFirms[tenant] = attached.filter((known) => known.firm_id !== firm);
        }
        return NO_CONTENT();
      }
      row.highest_role = String(body?.highest_role);
      const attached = world.workspaceFirms[tenant]?.find((known) => known.firm_id === firm);
      if (attached) attached.highest_role = row.highest_role;
      return json({ assignments_lowered: 0 });
    }
    if (parts[4] === "assignments" && parts.length === 5) return json({ assignments: people });
    if (parts[4] === "assignments") {
      const user = parts[5] ?? "";
      const held = people.find((known) => known.user_id === user);
      if (method === "DELETE") {
        if (!held) return refusal(404, "Workspace not found");
        world.assignments[key] = people.filter((known) => known !== held);
        return NO_CONTENT();
      }
      const who = members.find((known) => known.user_id === user);
      if (held) held.role = String(body?.role);
      else {
        people.push({
          user_id: user,
          role: String(body?.role),
          label: who?.label ?? null,
          firm_role: who?.firm_role ?? "STAFF",
        });
      }
      return NO_CONTENT();
    }
  }

  if (parts[2] === "members" && parts.length === 3) return json({ members });
  if (parts[2] === "members") {
    const who = members.find((known) => known.user_id === parts[3]);
    if (!who) return refusal(404, "Workspace not found");
    if (method === "DELETE") world.members[firm] = members.filter((known) => known !== who);
    else who.firm_role = body?.role as FirmMember["firm_role"];
    return NO_CONTENT();
  }

  if (parts[2] === "links" && parts.length === 3) {
    const kind = String(body?.kind);
    return json(
      {
        link: {
          id: "link-1",
          kind,
          firm_role: body?.firm_role ?? null,
          note: body?.note ?? null,
          created_at: "2026-12-25T06:00:00Z",
          expires_at: "2026-12-28T06:00:00Z",
        },
        token: kind === "MEMBER" ? "lmf_member_once" : "lmf_client_once",
      },
      201,
    );
  }
  if (parts[2] === "links") return NO_CONTENT();

  return refusal(404, `no handler for ${method} ${path}`);
}

/** Answer one request from `world`, recording it. */
export async function respond(
  world: World,
  input: RequestInfo | URL,
  init: RequestInit = {},
): Promise<Response> {
  const path = new URL(String(input)).pathname;
  const method = (init.method ?? "GET").toUpperCase();
  const body = typeof init.body === "string" ? JSON.parse(init.body) : null;
  world.calls.push({ method, path, body });
  const key = `${method} ${path}`;
  const failure = world.failures[key];
  if (failure) {
    if (!failure.sticky) delete world.failures[key];
    return refusal(failure.status, failure.message);
  }
  return answer(world, method, path, body);
}
