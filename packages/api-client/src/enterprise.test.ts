import { readFileSync } from "node:fs";

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import {
  CAPABILITY_LABELS,
  capabilityLabel,
  enterpriseApi,
  enterpriseRefusal,
  exportPending,
} from "./enterprise";
import { configureClientEnvironment, resetClientEnvironment } from "./env";

interface Sent {
  method: string;
  path: string;
  body: unknown;
}

let sent: Sent[];
let answers: Response[];

const reply = (body: unknown, status = 200): Response =>
  new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
const data = (value: unknown, status = 200) =>
  reply({ ok: true, data: value }, status);

beforeEach(() => {
  sent = [];
  answers = [];
  configureClientEnvironment({
    apiBaseUrl: "https://ledger.example",
    getAccessToken: () => "token",
    getTenantId: () => "tenant-open",
    fetchImpl: vi.fn(
      async (input: RequestInfo | URL, init: RequestInit = {}) => {
        const url = new URL(String(input));
        sent.push({
          method: init.method ?? "GET",
          path: url.pathname + url.search,
          body: typeof init.body === "string" ? JSON.parse(init.body) : null,
        });
        return answers.shift() ?? data({});
      },
    ) as typeof fetch,
  });
});
afterEach(resetClientEnvironment);

describe("roles", () => {
  it("creates, replaces and archives a role", async () => {
    const role = { name: "Clerk", capabilities: ["bill:draft"] };
    answers = [data({ role: { id: "r1", ...role, version: 1 } }, 201)];
    expect((await enterpriseApi.createRole(role)).id).toBe("r1");
    await enterpriseApi.updateRole("r1", 1, role);
    await enterpriseApi.archiveRole("r1", 2);
    expect(sent).toEqual([
      { method: "POST", path: "/api/v2/workspace/roles", body: role },
      {
        method: "POST",
        path: "/api/v2/workspace/roles/r1",
        body: { expected_version: 1, role },
      },
      {
        method: "POST",
        path: "/api/v2/workspace/roles/r1/archive",
        body: { expected_version: 2 },
      },
    ]);
  });

  it("hands a role to a member, an invitation and a firm's person", async () => {
    await enterpriseApi.giveRole("m1", 3, "r1");
    answers = [data({ link: { id: "l1" }, token: "lmi_x" })];
    const invited = await enterpriseApi.inviteWithRole({
      custom_role_id: "r1",
      note: "Asha",
    });
    expect(invited.token).toBe("lmi_x");
    answers = [
      reply({ roles: [{ id: "r1", name: "Clerk" }] }),
      new Response(null, { status: 204 }),
    ];
    expect((await enterpriseApi.firmRoles("f1", "t1"))[0]?.name).toBe("Clerk");
    await enterpriseApi.assignFirmRole("f1", "t1", "u1", "r1");
    expect(sent[0]?.body).toEqual({
      expected_version: 3,
      custom_role_id: "r1",
    });
    expect(sent[3]).toEqual({
      method: "PUT",
      path: "/api/v2/firm/firms/f1/clients/t1/assignments/u1",
      body: { custom_role_id: "r1" },
    });
  });

  it("has words for exactly the server's capabilities", () => {
    const source = readFileSync(
      new URL(
        "../../../apps/core/src/finance/authorization/roles.rs",
        import.meta.url,
      ),
      "utf8",
    );
    const known = [
      ...source.matchAll(/pub const [A-Z_]+: &str = "([a-z]+:[a-z]+)";/g),
    ].map((match) => match[1]);
    expect(known.length).toBeGreaterThan(20);
    expect(Object.keys(CAPABILITY_LABELS).sort()).toEqual(known.sort());
    expect(capabilityLabel("bill:approve")).toBe("Approve bills");
    expect(capabilityLabel("toString")).toBe("toString");
  });
});

describe("exports", () => {
  it("asks for one and downloads a file", async () => {
    answers = [
      data({ export: { id: "e1", status: "queued" } }, 201),
      new Response("zip bytes"),
    ];
    const made = await enterpriseApi.requestExport({
      kind: "audit",
      from: "2026-01-01",
      to: "2026-03-31",
    });
    expect(exportPending(made)).toBe(true);
    expect(exportPending({ status: "ready" })).toBe(false);
    const file = await enterpriseApi.downloadExport("e1", "audit-1.zip");
    expect(await file.text()).toBe("zip bytes");
    expect(sent.map((call) => call.path)).toEqual([
      "/api/v2/workspace/exports",
      "/api/v2/workspace/exports/e1/files/audit-1.zip",
    ]);
  });
});

describe("keys and webhooks", () => {
  it("gives back the key and the secret that are shown once", async () => {
    answers = [
      data({ api_key: { id: "k1" }, key: "lmk_x" }, 201),
      data({ webhook: { id: "w1" }, secret: "whsec_x" }, 201),
    ];
    const key = await enterpriseApi.createApiKey({
      name: "Shop",
      capabilities: ["party:write"],
      expires_in_days: 30,
    });
    expect(key.key).toBe("lmk_x");
    const hook = await enterpriseApi.addWebhook({
      url: "https://example.com/hook",
      events: ["journal.posted"],
    });
    expect(hook.secret).toBe("whsec_x");
    await enterpriseApi.revokeApiKey("k1");
    expect(sent[2]).toEqual({
      method: "POST",
      path: "/api/v2/workspace/api-keys/k1/revoke",
      body: null,
    });
  });

  it("narrows the delivery log and leaves out what was not asked", async () => {
    await enterpriseApi.deliveries();
    await enterpriseApi.deliveries({ state: "dead", limit: 20, cursor: null });
    expect(sent.map((call) => call.path)).toEqual([
      "/api/v2/workspace/webhook-deliveries",
      "/api/v2/workspace/webhook-deliveries?state=dead&limit=20",
    ]);
  });

  it("names a refusal a screen can explain", async () => {
    answers = [
      reply(
        {
          error: {
            code: "CAPABILITY_NOT_GRANTABLE",
            reason: "One of these capabilities can never be given this way",
            next_action: "choose something else",
          },
        },
        403,
      ),
    ];
    const error = await enterpriseApi
      .createApiKey({ name: "Shop", capabilities: ["payment:release"] })
      .catch((caught: unknown) => caught);
    expect(enterpriseRefusal(error)).toBe("capabilityNotGrantable");
    expect(enterpriseRefusal(new Error("other"))).toBeNull();
  });
});
