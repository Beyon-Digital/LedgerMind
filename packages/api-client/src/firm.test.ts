import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { configureClientEnvironment, resetClientEnvironment } from "./env";
import { ApiError } from "./errors";
import {
  FIRM_CLIENT_ROLES,
  FIRM_REFUSALS,
  CLIENT_STATUS_LABELS,
  assignableRoles,
  clientStatuses,
  firmApi,
  firmRoleLabel,
  roleWithin,
  type FirmClientSummary,
} from "./firm";

interface Sent {
  method: string;
  path: string;
  body: unknown;
}

let sent: Sent[];
/** The query string of each call, in order (`sent` keeps the path only). */
let queries: string[];
let answers: Response[];

function reply(data: unknown, status = 200): Response {
  return new Response(JSON.stringify(data), {
    status,
    headers: { "content-type": "application/json" },
  });
}

const empty = (): Response => new Response(null, { status: 204 });

beforeEach(() => {
  sent = [];
  queries = [];
  answers = [];
  configureClientEnvironment({
    apiBaseUrl: "https://ledger.example",
    getAccessToken: () => "token",
    getTenantId: () => "tenant-open",
    fetchImpl: vi.fn(
      async (input: RequestInfo | URL, init: RequestInit = {}) => {
        sent.push({
          method: init.method ?? "GET",
          path: new URL(String(input)).pathname,
          body: typeof init.body === "string" ? JSON.parse(init.body) : null,
        });
        queries.push(new URL(String(input)).search);
        return answers.shift() ?? reply({});
      },
    ) as typeof fetch,
  });
});
afterEach(resetClientEnvironment);

const SUMMARY: FirmClientSummary = {
  needs_you: 0,
  bank_lines_to_review: 0,
  receivables_overdue_count: 0,
  receivables_overdue_total: "0.0000",
  payables_overdue_count: 0,
  payables_overdue_total: "0.0000",
  currency: "INR",
  close_state: null,
  refreshed_at: "2026-12-25T06:00:00Z",
};

describe("firmApi", () => {
  it("lists and creates firms", async () => {
    answers = [
      reply({
        firms: [
          { id: "f1", name: "Rao & Co", firm_role: "PARTNER", clients: 3 },
        ],
      }),
      reply({ id: "f2", name: "New firm", firm_role: "PARTNER" }, 201),
    ];
    expect(await firmApi.firms()).toEqual([
      { id: "f1", name: "Rao & Co", firm_role: "PARTNER", clients: 3 },
    ]);
    expect(await firmApi.createFirm("New firm")).toEqual({
      id: "f2",
      name: "New firm",
      firm_role: "PARTNER",
    });
    expect(sent).toEqual([
      { method: "GET", path: "/api/v2/firm/firms", body: null },
      {
        method: "POST",
        path: "/api/v2/firm/firms",
        body: { name: "New firm" },
      },
    ]);
  });

  it("reads a firm's clients and unwraps the list", async () => {
    const client = {
      tenant_id: "t1",
      name: "Acme",
      highest_role: "FINANCE_MANAGER",
      attached_at: "2026-12-01T00:00:00Z",
      your_role: null,
      people: 2,
      summary: null,
    };
    answers = [reply({ clients: [client] })];
    expect(await firmApi.clients("f1")).toEqual([client]);
    expect(sent[0]).toEqual({
      method: "GET",
      path: "/api/v2/firm/firms/f1/clients",
      body: null,
    });
  });

  it("attaches, changes the highest role of and ends a client", async () => {
    answers = [
      reply(
        { firm_id: "f1", tenant_id: "t1", highest_role: "FINANCE_MANAGER" },
        201,
      ),
      reply({ assignments_lowered: 2 }),
      empty(),
    ];
    expect((await firmApi.attachOwn("f1", "t1")).highest_role).toBe(
      "FINANCE_MANAGER",
    );
    expect(await firmApi.setHighestRole("f1", "t1", "DATA_ENTRY")).toEqual({
      assignments_lowered: 2,
    });
    await expect(firmApi.endClient("f1", "t1")).resolves.toBeUndefined();
    expect(sent).toEqual([
      {
        method: "POST",
        path: "/api/v2/firm/firms/f1/clients",
        body: { tenant_id: "t1" },
      },
      {
        method: "PATCH",
        path: "/api/v2/firm/firms/f1/clients/t1",
        body: { highest_role: "DATA_ENTRY" },
      },
      {
        method: "DELETE",
        path: "/api/v2/firm/firms/f1/clients/t1",
        body: null,
      },
    ]);
  });

  it("reads and writes a client's assignments", async () => {
    answers = [
      reply({
        assignments: [
          {
            user_id: "u1",
            role: "DATA_ENTRY",
            label: "Asha",
            firm_role: "STAFF",
          },
        ],
      }),
      empty(),
      empty(),
    ];
    expect(await firmApi.assignments("f1", "t1")).toHaveLength(1);
    await firmApi.assign("f1", "t1", "u1", "CA_PARTNER");
    await firmApi.unassign("f1", "t1", "u1");
    expect(sent).toEqual([
      {
        method: "GET",
        path: "/api/v2/firm/firms/f1/clients/t1/assignments",
        body: null,
      },
      {
        method: "PUT",
        path: "/api/v2/firm/firms/f1/clients/t1/assignments/u1",
        body: { role: "CA_PARTNER" },
      },
      {
        method: "DELETE",
        path: "/api/v2/firm/firms/f1/clients/t1/assignments/u1",
        body: null,
      },
    ]);
  });

  it("reads members, changes a role and removes one", async () => {
    answers = [
      reply({
        members: [
          {
            user_id: "u1",
            firm_role: "PARTNER",
            label: null,
            created_at: "2026-12-01T00:00:00Z",
            you: true,
            clients: 0,
          },
        ],
      }),
      empty(),
      empty(),
    ];
    expect((await firmApi.members("f1"))[0]?.you).toBe(true);
    await firmApi.changeMemberRole("f1", "u2", "MANAGER");
    await firmApi.removeMember("f1", "u2");
    expect(sent.slice(1)).toEqual([
      {
        method: "PATCH",
        path: "/api/v2/firm/firms/f1/members/u2",
        body: { role: "MANAGER" },
      },
      {
        method: "DELETE",
        path: "/api/v2/firm/firms/f1/members/u2",
        body: null,
      },
    ]);
  });

  it("creates a member link with its role and a client link without one", async () => {
    const link = {
      id: "l1",
      kind: "MEMBER",
      firm_role: "STAFF",
      note: "Asha",
      created_at: "2026-12-25T00:00:00Z",
      expires_at: "2026-12-28T00:00:00Z",
    };
    answers = [
      reply({ link, token: "lmf_once" }, 201),
      reply(
        { link: { ...link, kind: "CLIENT", firm_role: null }, token: "lmf_c" },
        201,
      ),
      empty(),
    ];
    const created = await firmApi.createLink("f1", {
      kind: "MEMBER",
      firm_role: "STAFF",
      note: "Asha",
      ttl_hours: 72,
    });
    expect(created.token).toBe("lmf_once");
    await firmApi.createLink("f1", { kind: "CLIENT" });
    await firmApi.revokeLink("f1", "l1");
    expect(sent).toEqual([
      {
        method: "POST",
        path: "/api/v2/firm/firms/f1/links",
        body: {
          kind: "MEMBER",
          firm_role: "STAFF",
          note: "Asha",
          ttl_hours: 72,
        },
      },
      {
        method: "POST",
        path: "/api/v2/firm/firms/f1/links",
        body: { kind: "CLIENT" },
      },
      {
        method: "DELETE",
        path: "/api/v2/firm/firms/f1/links/l1",
        body: null,
      },
    ]);
  });

  it("lists the links that can still be used, without a token", async () => {
    const link = {
      id: "l1",
      kind: "CLIENT",
      firm_role: null,
      note: null,
      created_at: "2026-12-25T00:00:00Z",
      expires_at: "2026-12-28T00:00:00Z",
    };
    answers = [reply({ links: [link] })];
    expect(await firmApi.links("f1")).toEqual([link]);
    expect(sent[0]).toEqual({
      method: "GET",
      path: "/api/v2/firm/firms/f1/links",
      body: null,
    });
  });

  it("tells a dead link, a link of the other kind and a workspace that is not the caller's apart", async () => {
    const refused = (code: string, message: string): Response =>
      reply({ error: { code, message } }, 403);
    answers = [
      refused(FIRM_REFUSALS.linkNotUsable, "This link can no longer be used"),
      refused(FIRM_REFUSALS.linkWrongKind, "This link is for something else"),
      refused(
        FIRM_REFUSALS.notWorkspaceOwner,
        "Only the workspace's owner can do this",
      ),
    ];
    const attach = { tenant_id: "t1", highest_role: "CA_PARTNER" };
    const codes: (string | undefined)[] = [];
    for (const call of [
      () => firmApi.acceptMemberLink("lmf_used"),
      () => firmApi.acceptMemberLink("lmf_client"),
      () => firmApi.acceptClientLink("lmf_c", attach),
    ]) {
      const error = await call().catch((caught: unknown) => caught);
      expect(error).toBeInstanceOf(ApiError);
      expect((error as ApiError).status).toBe(403);
      codes.push((error as ApiError).code);
    }
    expect(codes).toEqual([
      "FIRM_LINK_NOT_USABLE",
      "FIRM_LINK_WRONG_KIND",
      "NOT_WORKSPACE_OWNER",
    ]);
  });

  it("accepts links and keeps the token in the path, encoded", async () => {
    answers = [
      reply({ id: "f1", name: "Rao & Co", firm_role: "STAFF" }),
      reply({ id: "f1", name: "Rao & Co" }),
      reply(
        { firm_id: "f1", tenant_id: "t1", highest_role: "CA_PARTNER" },
        201,
      ),
    ];
    await firmApi.acceptMemberLink("lmf_a/b");
    await firmApi.clientLink("lmf_c");
    await firmApi.acceptClientLink("lmf_c", {
      tenant_id: "t1",
      highest_role: "CA_PARTNER",
    });
    expect(sent).toEqual([
      {
        method: "POST",
        path: "/api/v2/firm/member-links/lmf_a%2Fb/accept",
        body: null,
      },
      { method: "GET", path: "/api/v2/firm/client-links/lmf_c", body: null },
      {
        method: "POST",
        path: "/api/v2/firm/client-links/lmf_c/accept",
        body: { tenant_id: "t1", highest_role: "CA_PARTNER" },
      },
    ]);
  });

  it("reads the inbox across clients a page at a time", async () => {
    const item = {
      key: "work_item:w1",
      kind: "work_item",
      id: "w1",
      title: "Look at this",
      detail: null,
      who: "Raised automatically",
      created_at: "2026-12-25T06:00:00+00:00",
      expires_at: null,
      amount: null,
      currency: null,
      readable: null,
      rule: null,
      waiting_reason: { code: "work_item", words: "A person needs to look" },
      decide: { kind: "open_record", href_kind: "work_item", id: "w1" },
      open: { href_kind: "work_item", id: "w1" },
      record: null,
      workspace: { tenant_id: "t1", name: "Acme" },
    };
    answers = [
      reply({ items: [item], next_cursor: "next page", count: 2 }),
      reply({ items: [], next_cursor: null, count: 2 }),
    ];
    const first = await firmApi.inbox("f1");
    expect(first.items[0]?.workspace).toEqual({
      tenant_id: "t1",
      name: "Acme",
    });
    expect(first.count).toBe(2);
    const second = await firmApi.inbox("f1", {
      limit: 25,
      cursor: first.next_cursor,
    });
    expect(second.next_cursor).toBeNull();
    expect(sent).toEqual([
      { method: "GET", path: "/api/v2/firm/firms/f1/inbox", body: null },
      { method: "GET", path: "/api/v2/firm/firms/f1/inbox", body: null },
    ]);
    // No query when nothing is asked for; the cursor is sent encoded.
    expect(queries).toEqual(["", "?limit=25&cursor=next+page"]);
  });

  it("reads the firms attached to a workspace", async () => {
    answers = [
      reply({
        firms: [
          {
            firm_id: "f1",
            name: "Rao & Co",
            highest_role: "FINANCE_MANAGER",
            attached_at: "2026-12-01T00:00:00Z",
            people: 4,
          },
        ],
      }),
    ];
    expect((await firmApi.workspaceFirms("t1"))[0]?.people).toBe(4);
    expect(sent[0]?.path).toBe("/api/v2/firm/workspaces/t1/firms");
  });

  it("raises the server's refusal with its status and code", async () => {
    answers = [
      reply(
        {
          error: {
            code: "CONFLICT",
            message: "a firm needs at least one partner",
          },
        },
        409,
      ),
    ];
    const refusal = await firmApi.removeMember("f1", "u1").catch((e) => e);
    expect(refusal).toBeInstanceOf(ApiError);
    expect(refusal).toMatchObject({ status: 409, code: "CONFLICT" });
    expect((refusal as ApiError).message).toContain(
      "a firm needs at least one partner",
    );
  });
});

describe("roleWithin", () => {
  // The same table as `firms::role_within` gives for the server's roles.
  it("admits every firm role under a finance manager and each role under itself", () => {
    for (const role of FIRM_CLIENT_ROLES) {
      expect(roleWithin(role, "FINANCE_MANAGER")).toBe(true);
      expect(roleWithin(role, role)).toBe(true);
    }
  });

  it("refuses what the highest role cannot do", () => {
    expect(roleWithin("FINANCE_MANAGER", "EXTERNAL_AUDITOR")).toBe(false);
    expect(roleWithin("DATA_ENTRY", "EXTERNAL_AUDITOR")).toBe(false);
    expect(roleWithin("CA_PARTNER", "EXTERNAL_AUDITOR")).toBe(false);
    expect(roleWithin("FINANCE_MANAGER", "DATA_ENTRY")).toBe(false);
    expect(roleWithin("EXTERNAL_AUDITOR", "DATA_ENTRY")).toBe(false);
    expect(roleWithin("DATA_ENTRY", "CA_PARTNER")).toBe(false);
    expect(roleWithin("EXTERNAL_AUDITOR", "CA_PARTNER")).toBe(true);
  });

  it("never admits the owner or an unknown role", () => {
    expect(roleWithin("COMPANY_OWNER", "FINANCE_MANAGER")).toBe(false);
    expect(roleWithin("FINANCE_MANAGER", "COMPANY_OWNER")).toBe(false);
    expect(roleWithin("nobody", "FINANCE_MANAGER")).toBe(false);
  });

  it("lists what may be offered, in the roles' own order", () => {
    expect(assignableRoles("CA_PARTNER")).toEqual([
      "EXTERNAL_AUDITOR",
      "CA_PARTNER",
    ]);
    expect(assignableRoles("COMPANY_OWNER")).toEqual([]);
  });
});

describe("clientStatuses", () => {
  it("has no status until the summary exists", () => {
    expect(clientStatuses(null)).toEqual([]);
  });

  it("can need a person and be overdue at once", () => {
    expect(
      clientStatuses({ ...SUMMARY, needs_you: 2, payables_overdue_count: 1 }),
    ).toEqual(["NEEDS_YOU", "OVERDUE"]);
  });

  it("counts bank lines waiting for review as needing a person", () => {
    expect(clientStatuses({ ...SUMMARY, bank_lines_to_review: 4 })).toEqual([
      "NEEDS_YOU",
    ]);
  });

  it("is overdue when receivables or payables are late", () => {
    expect(
      clientStatuses({ ...SUMMARY, receivables_overdue_count: 1 }),
    ).toEqual(["OVERDUE"]);
    expect(clientStatuses({ ...SUMMARY, payables_overdue_count: 3 })).toEqual([
      "OVERDUE",
    ]);
  });

  it("is up to date otherwise", () => {
    expect(clientStatuses(SUMMARY)).toEqual(["UP_TO_DATE"]);
  });

  it("says each status and firm role in words", () => {
    expect(CLIENT_STATUS_LABELS.NEEDS_YOU).toBe("Needs you");
    expect(CLIENT_STATUS_LABELS.UP_TO_DATE).toBe("Up to date");
    expect(firmRoleLabel("PARTNER")).toBe("Partner");
    expect(firmRoleLabel("SOMETHING_NEW")).toBe("Something new");
  });
});
