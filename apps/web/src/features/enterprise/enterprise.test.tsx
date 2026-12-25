import { cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiError, resetClientEnvironment, type Webhook } from "@finops/api-client";
import { toast } from "@finops/ui/primitives";

import { clearWorkspace } from "../../lib/active-workspace";
import * as files from "../../lib/save-file";
import { AiRecordsPage } from "../ai-records/AiRecordsPage";
import { data, json, mount, serve, type Call } from "../lists/testTransport";
import { SettingsPage } from "../settings/SettingsPage";
import { TeamPanel } from "../settings/TeamPanel";
import { ApiKeysSection } from "./ApiKeysSection";
import { DutyConflicts } from "./DutyConflicts";
import { ExportsSection, sizeWords } from "./ExportsSection";
import { RolesSection } from "./RolesSection";
import { WebhooksSection, addressError } from "./WebhooksSection";
import { enterpriseMessage } from "./api";
import { groupCapabilities } from "./parts";

const ROOT = "/api/v2/workspace";
const IDENTITY = "/api/v2/finance/identity";

afterEach(() => {
  toast.clear();
  cleanup();
  clearWorkspace();
  resetClientEnvironment();
  vi.restoreAllMocks();
  window.history.replaceState({}, "", "/");
});

const clerk = {
  id: "r-1",
  name: "Bill clerk",
  description: "Enters bills",
  capabilities: ["bill:draft", "party:read"],
  extra_scopes: [],
  version: 2,
  people: 3,
};
const roles = {
  built_in: [
    { role: "DATA_ENTRY", capabilities: ["bill:draft", "invoice:draft", "party:read"] },
    { role: "EXTERNAL_AUDITOR", capabilities: ["audit:read"] },
  ],
  custom: [clerk],
  capabilities: ["party:read", "invoice:draft", "bill:draft", "bill:approve", "audit:read"],
  extra_scopes: ["tax:read"],
};

function world(handler: (call: Call) => Response | undefined, role = "COMPANY_OWNER") {
  return serve((call) => {
    const own = handler(call);
    if (own) return own;
    if (call.name === "/api/v2/finance/capabilities")
      return json({ scope: { role, granted_capabilities: ["audit:read"] } });
    if (call.name === `${ROOT}/roles` && call.method === "GET") return data(roles);
    return undefined;
  });
}
const refusal = (status: number, code: string, reason: string) =>
  json({ error: { code, reason, message: reason } }, status);
const sent = (server: { calls: Call[] }, name: string) =>
  server.calls.filter((c) => c.name === name && c.method === "POST");

describe("custom roles", () => {
  it("says what a role can do in plain words and makes one from a built-in role", async () => {
    const server = world((call) =>
      call.name === `${ROOT}/roles` && call.method === "POST"
        ? data({ role: { ...clerk, id: "r-2" } })
        : undefined,
    );
    const user = userEvent.setup();
    mount(<RolesSection />);
    expect(await screen.findByText("Enter bills, See customers and vendors")).toBeVisible();
    expect(screen.getByText("Enters bills · 3 people have it")).toBeVisible();
    expect(document.body.textContent).not.toMatch(/bill:draft/);

    await user.click(screen.getByRole("button", { name: "New role" }));
    const dialog = within(await screen.findByRole("dialog", { name: "New role" }));
    await user.click(dialog.getByRole("button", { name: "Create role" }));
    expect(dialog.getByText("Enter a name.")).toBeVisible();
    expect(dialog.getByText("Choose at least one thing this role can do.")).toBeVisible();

    await user.type(dialog.getByLabelText(/^Name/), "Junior");
    await user.click(dialog.getByRole("combobox", { name: "Start from" }));
    await user.click(await screen.findByRole("option", { name: "Data entry" }));
    expect(dialog.getByRole("checkbox", { name: "Draft invoices" })).toBeChecked();
    await user.click(dialog.getByRole("checkbox", { name: "Draft invoices" }));
    await user.click(dialog.getByRole("checkbox", { name: "See tax work" }));
    await user.click(dialog.getByRole("button", { name: "Create role" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(sent(server, `${ROOT}/roles`)[0]!.body).toEqual({
      name: "Junior",
      description: null,
      capabilities: ["party:read", "bill:draft"],
      extra_scopes: ["tax:read"],
    });
  });

  it("warns who a change reaches, sends the version seen, and explains a refused archive", async () => {
    const server = world((call) => {
      if (call.name === `${ROOT}/roles/r-1`) return data({ role: clerk, people: 3 });
      if (call.name === `${ROOT}/roles/r-1/archive`)
        return refusal(
          409,
          "VERSION_CONFLICT",
          "somebody holds this role; change their role first",
        );
      return undefined;
    });
    const user = userEvent.setup();
    mount(<RolesSection />);
    await user.click(await screen.findByRole("button", { name: "Edit Bill clerk" }));
    const edit = within(await screen.findByRole("dialog", { name: "Edit role" }));
    expect(edit.getByText("3 people have it. A change applies to them at once.")).toBeVisible();
    await user.click(edit.getByRole("checkbox", { name: "Approve bills" }));
    await user.click(edit.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(sent(server, `${ROOT}/roles/r-1`)[0]!.body).toMatchObject({
      expected_version: 2,
      role: { capabilities: ["bill:draft", "party:read", "bill:approve"] },
    });

    await user.click(screen.getByRole("button", { name: "Archive Bill clerk" }));
    const archive = within(await screen.findByRole("dialog", { name: "Archive Bill clerk?" }));
    await user.click(archive.getByRole("button", { name: "Archive" }));
    expect(await archive.findByRole("alert")).toHaveTextContent(
      "People or open invitations still use this role. Give them another first.",
    );
  });

  it("gives a member the role, and offers it in an invitation", async () => {
    const server = world((call) => {
      if (call.name === `${IDENTITY}/members`)
        return data({
          items: [
            {
              membership_id: "m-1",
              user_id: "u-1",
              role: "DATA_ENTRY",
              custom_role_id: null,
              custom_role_name: null,
              granted_scopes: [],
              version: 5,
              label: "Asha",
              is_you: false,
              created_at: "2026-11-01T00:00:00Z",
            },
          ],
        });
      if (call.name === `${IDENTITY}/invite-links` && call.method === "GET")
        return data({
          items: [
            {
              id: "l-1",
              role: "DATA_ENTRY",
              custom_role_id: "r-1",
              note: "Dev",
              status: "PENDING",
              created_at: "2026-11-01T00:00:00Z",
              expires_at: "2026-11-04T00:00:00Z",
              accepted_at: null,
            },
          ],
          invitable_roles: ["DATA_ENTRY", "EXTERNAL_AUDITOR"],
        });
      if (call.name === `${IDENTITY}/invite-links`)
        return data({ link: { id: "l-2" }, token: "tok-1" });
      if (call.name === `${IDENTITY}/members/m-1/role`) return data({});
      return undefined;
    });
    const user = userEvent.setup();
    mount(<TeamPanel />);
    // The invitation says the workspace's own role, not the built-in one under it.
    expect(await screen.findByText(/^Bill clerk · Expires/)).toBeVisible();
    await user.click(await screen.findByRole("combobox", { name: "Role for Asha" }));
    await user.click(await screen.findByRole("option", { name: "Bill clerk" }));
    await waitFor(() => expect(sent(server, `${IDENTITY}/members/m-1/role`)).toHaveLength(1));
    expect(sent(server, `${IDENTITY}/members/m-1/role`)[0]!.body).toEqual({
      expected_version: 5,
      custom_role_id: "r-1",
    });

    await user.click(screen.getByRole("button", { name: "Invite someone" }));
    const dialog = within(await screen.findByRole("dialog", { name: "Invite someone" }));
    await user.click(dialog.getByRole("radio", { name: "Bill clerk" }));
    await user.click(dialog.getByRole("button", { name: "Create link" }));
    expect(await dialog.findByLabelText("Invite link")).toHaveDisplayValue(/token=tok-1/);
    expect(sent(server, `${IDENTITY}/invite-links`)[0]!.body).toEqual({
      custom_role_id: "r-1",
      ttl_hours: 72,
    });
  });

  it("groups what can be chosen and never loses one it does not know", () => {
    expect(groupCapabilities(["bill:draft", "space:launch"])).toEqual([
      { title: "Purchases", items: ["bill:draft"] },
      { title: "Other", items: ["space:launch"] },
    ]);
  });
});

describe("duty conflicts", () => {
  const rule = {
    code: "BILL_ENTRY_APPROVAL",
    reason: "Can enter a bill and approve it.",
    capabilities: ["bill:draft", "bill:approve"],
  };
  it("names each person or key and why it matters", async () => {
    world((call) =>
      call.name === `${ROOT}/duty-conflicts`
        ? data({
            checked: 3,
            rules: [rule],
            people: [
              {
                membership_id: "m-1",
                user_id: "u-1",
                api_key_id: null,
                label: "Asha",
                role: "CUSTOM",
                role_name: "Bill clerk",
                conflicts: [rule],
              },
              {
                membership_id: "m-2",
                user_id: null,
                api_key_id: "k-1",
                label: "Shop",
                role: "API_KEY",
                role_name: null,
                conflicts: [rule],
              },
            ],
          })
        : undefined,
    );
    mount(<DutyConflicts />);
    const list = within(await screen.findByRole("list", { name: "Duty conflicts" }));
    expect(list.getByText("Asha")).toHaveTextContent("Asha · Bill clerk");
    expect(list.getByText("Shop (API key)")).toBeVisible();
    expect(list.getAllByText("Can enter a bill and approve it.")).toHaveLength(2);
  });

  it("says so when there are none", async () => {
    world((call) =>
      call.name === `${ROOT}/duty-conflicts`
        ? data({ checked: 4, people: [], rules: [rule] })
        : undefined,
    );
    mount(<DutyConflicts />);
    expect(await screen.findByText("None among 4 people and keys")).toBeVisible();
  });
});

describe("export", () => {
  it("asks for one, and downloads its files", async () => {
    const save = vi.spyOn(files, "saveFile").mockImplementation(() => undefined);
    const ready = {
      id: "e-1",
      kind: "workspace",
      from: null,
      to: null,
      status: "ready",
      files: [{ name: "tables.zip", bytes: 1_400_000, sha256: "x" }],
      failure: null,
      requested_by: "u-1",
      requested_at: "2026-12-20T00:00:00Z",
      ready_at: "2026-12-20T00:05:00Z",
      expires_at: "2026-12-27T00:05:00Z",
    };
    const server = world((call) => {
      if (call.name === `${ROOT}/exports` && call.method === "GET")
        return data({ items: [ready], keep_days: 7 });
      if (call.name === `${ROOT}/exports`)
        return refusal(409, "VERSION_CONFLICT", "an export is already being prepared");
      if (call.name === `${ROOT}/exports/e-1/files/tables.zip`) return new Response("zip");
      return undefined;
    });
    const user = userEvent.setup();
    mount(<ExportsSection />);
    expect(await screen.findByText("Whole workspace")).toBeVisible();
    expect(screen.getByText("Ready")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Download tables.zip" }));
    await waitFor(() => expect(save).toHaveBeenCalledWith("tables.zip", expect.anything()));

    await user.click(screen.getByRole("button", { name: "New export" }));
    const dialog = within(await screen.findByRole("dialog", { name: "New export" }));
    expect(dialog.getByText("Its files are deleted after 7 days.")).toBeVisible();
    await user.click(dialog.getByRole("radio", { name: /Audit log/ }));
    await user.click(dialog.getByRole("button", { name: "Start export" }));
    expect(await dialog.findByRole("alert")).toHaveTextContent(
      "An export is already being prepared.",
    );
    expect(sent(server, `${ROOT}/exports`)[0]!.body).toEqual({ kind: "audit" });
  });

  it("gives sizes in words", () => {
    expect([999, 1_400, 48_000_000, 2_100_000_000].map(sizeWords)).toEqual([
      "999 bytes",
      "1.4 KB",
      "48 MB",
      "2.1 GB",
    ]);
  });
});

describe("API keys", () => {
  const key = {
    id: "k-1",
    name: "Shop",
    prefix: "lmk_abcd",
    capabilities: ["invoice:draft"],
    created_by: "u-1",
    created_at: "2026-12-01T00:00:00Z",
    expires_at: "2027-03-01T00:00:00Z",
    last_used_at: null,
    revoked_at: null,
    status: "active",
  };
  it("shows a new key once, and it is gone after", async () => {
    const SHOWN_ONCE = "lmk_abcd_the_whole";
    const server = world((call) => {
      if (call.name === `${ROOT}/api-keys` && call.method === "GET")
        return data({
          items: [key],
          capabilities: ["invoice:draft", "party:read"],
          max_days: 365,
        });
      if (call.name === `${ROOT}/api-keys`) return data({ api_key: key, key: SHOWN_ONCE });
      return undefined;
    });
    const user = userEvent.setup();
    const client = mount(<ApiKeysSection />);
    await user.click(await screen.findByRole("button", { name: "New key" }));
    const dialog = within(await screen.findByRole("dialog", { name: "New API key" }));
    await user.type(dialog.getByLabelText(/What is it for/), "Shop");
    await user.click(dialog.getByRole("checkbox", { name: "Draft invoices" }));
    await user.click(dialog.getByRole("button", { name: "Create key" }));
    const made = within(await screen.findByRole("dialog", { name: "Your new API key" }));
    expect(made.getByLabelText("API key")).toHaveValue(SHOWN_ONCE);
    expect(made.getByText("Copy it now. It can’t be shown again.")).toBeVisible();
    await user.click(made.getByRole("button", { name: "Copy" }));
    expect(await navigator.clipboard.readText()).toBe(SHOWN_ONCE);
    expect(await made.findByText("Copied")).toBeVisible();
    await user.click(made.getByRole("button", { name: "Done" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(document.body.innerHTML).not.toContain(SHOWN_ONCE);
    // Not kept with the queries, nor in any browser storage.
    expect(
      JSON.stringify(
        client
          .getQueryCache()
          .getAll()
          .map((q) => q.state.data),
      ),
    ).not.toContain(SHOWN_ONCE);
    expect(JSON.stringify({ ...localStorage, ...sessionStorage })).not.toContain(SHOWN_ONCE);
    expect(sent(server, `${ROOT}/api-keys`)[0]!.body).toEqual({
      name: "Shop",
      capabilities: ["invoice:draft"],
      expires_in_days: 90,
    });
  });

  it("revokes a key after asking", async () => {
    const server = world((call) => {
      if (call.name === `${ROOT}/api-keys` && call.method === "GET")
        return data({ items: [key], capabilities: [], max_days: 365 });
      if (call.name === `${ROOT}/api-keys/k-1/revoke`) return data({ revoked: "k-1" });
      return undefined;
    });
    const user = userEvent.setup();
    mount(<ApiKeysSection />);
    await user.click(await screen.findByRole("button", { name: "Revoke Shop" }));
    expect(sent(server, `${ROOT}/api-keys/k-1/revoke`)).toHaveLength(0);
    const dialog = within(await screen.findByRole("dialog", { name: "Revoke Shop?" }));
    await user.click(dialog.getByRole("button", { name: "Revoke" }));
    await waitFor(() => expect(sent(server, `${ROOT}/api-keys/k-1/revoke`)).toHaveLength(1));
  });
});

describe("webhooks", () => {
  const hook: Webhook = {
    id: "w-1",
    url: "https://hooks.example.com/in",
    description: "Shop",
    events: ["bill.posted"],
    status: "active",
    version: 4,
    undelivered: 1,
    created_at: "2026-12-01T00:00:00Z",
  };
  const dead = {
    id: "d-1",
    endpoint_id: "w-1",
    url: hook.url,
    event: "bill.posted",
    state: "dead",
    attempts: 8,
    next_attempt_at: null,
    created_at: "2026-12-02T00:00:00Z",
    finished_at: "2026-12-04T00:00:00Z",
    last_attempt_at: "2026-12-04T00:00:00Z",
    last_status: 500,
    last_error: null,
  };
  const base = (call: Call) => {
    if (call.name === `${ROOT}/webhooks` && call.method === "GET")
      return data({
        items: [hook],
        events: [{ name: "bill.posted", words: "A bill was posted to the books" }],
      });
    if (call.name === `${ROOT}/webhook-deliveries`)
      return data({ items: [dead], next_cursor: null });
    if (call.name === `${ROOT}/webhook-deliveries/d-1`)
      return data({
        ...dead,
        log: [{ at: "2026-12-02T00:00:00Z", status: 500, error: null, took_ms: 41 }],
      });
    return undefined;
  };

  it("adds an address, shows its secret once, and says when the server cannot keep one", async () => {
    let refuse = true;
    const server = world((call) => {
      if (call.name === `${ROOT}/webhooks` && call.method === "POST")
        return refuse
          ? refusal(503, "SECRETS_KEY_UNAVAILABLE", "no key")
          : data({ webhook: hook, secret: "whsec_1" });
      return base(call);
    });
    const user = userEvent.setup();
    mount(<WebhooksSection />);
    await user.click(await screen.findByRole("button", { name: "New webhook" }));
    const dialog = within(await screen.findByRole("dialog", { name: "New webhook" }));
    await user.type(dialog.getByLabelText(/Address/), "http://hooks.example.com");
    await user.click(dialog.getByRole("button", { name: "Add webhook" }));
    expect(dialog.getByText("The address must start with https://.")).toBeVisible();
    await user.clear(dialog.getByLabelText(/Address/));
    await user.type(dialog.getByLabelText(/Address/), "https://hooks.example.com/in");
    await user.click(dialog.getByRole("checkbox", { name: "A bill was posted to the books" }));
    await user.click(dialog.getByRole("button", { name: "Add webhook" }));
    expect(await dialog.findByRole("alert")).toHaveTextContent(/can’t keep a signing secret/);
    refuse = false;
    await user.click(dialog.getByRole("button", { name: "Add webhook" }));
    expect(await screen.findByRole("textbox", { name: "Signing secret" })).toHaveValue("whsec_1");
    await user.click(screen.getByRole("button", { name: "Done" }));
    await waitFor(() => expect(document.body.innerHTML).not.toContain("whsec_1"));
    expect(sent(server, `${ROOT}/webhooks`)[1]!.body).toEqual({
      url: "https://hooks.example.com/in",
      description: null,
      events: ["bill.posted"],
    });
  });

  it("shows why a message was not delivered and sends it again", async () => {
    const server = world((call) =>
      call.name === `${ROOT}/webhook-deliveries/d-1/resend` ? data({ queued: "d-1" }) : base(call),
    );
    const user = userEvent.setup();
    mount(<WebhooksSection />);
    expect(await screen.findByText("1 not delivered")).toBeVisible();
    const list = within(await screen.findByRole("list", { name: "Messages sent" }));
    await user.click(list.getByRole("button", { name: /A bill was posted.*Answered 500/ }));
    const dialog = within(await screen.findByRole("dialog"));
    expect(await dialog.findByText("Answered 500")).toBeVisible();
    await user.click(dialog.getByRole("button", { name: "Send again" }));
    await waitFor(() =>
      expect(sent(server, `${ROOT}/webhook-deliveries/d-1/resend`)).toHaveLength(1),
    );
  });

  it("pauses an address with the version seen", async () => {
    const server = world((call) =>
      call.name === `${ROOT}/webhooks/w-1`
        ? data({ webhook: { ...hook, status: "paused" } })
        : base(call),
    );
    const user = userEvent.setup();
    mount(<WebhooksSection />);
    await user.click(await screen.findByRole("button", { name: "More for Shop" }));
    await user.click(await screen.findByRole("menuitem", { name: "Pause" }));
    await waitFor(() => expect(sent(server, `${ROOT}/webhooks/w-1`)).toHaveLength(1));
    expect(sent(server, `${ROOT}/webhooks/w-1`)[0]!.body).toEqual({
      expected_version: 4,
      paused: true,
    });
  });

  it("takes only addresses the server would", () => {
    expect(addressError("https://a.example.com/x")).toBeNull();
    expect(addressError("https://a.example.com:8443")).toMatch(/port/);
    expect(addressError("https://localhost")).toMatch(/public internet/);
    expect(addressError("nonsense")).toMatch(/full address/);
  });
});

describe("who sees them", () => {
  const open = (tab: string) => window.history.replaceState({}, "", `/app/settings?tab=${tab}`);

  it("gives the owner a tab of its own", async () => {
    open("data");
    world(() => undefined);
    mount(<SettingsPage />);
    expect(await screen.findByRole("tab", { name: "Data and API" })).toBeVisible();
    expect(await screen.findByRole("heading", { name: "API keys" })).toBeVisible();
  });

  it("gives anyone else none of it, and asks the server for none of it", async () => {
    open("data");
    const server = world(() => undefined, "FINANCE_MANAGER");
    mount(<SettingsPage />);
    await waitFor(() =>
      expect(server.calls.some((c) => c.name === "/api/v2/finance/capabilities")).toBe(true),
    );
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(screen.queryByRole("tab", { name: "Data and API" })).toBeNull();
    expect(server.calls.some((c) => c.name.startsWith(ROOT))).toBe(false);
  });

  it("shows who opened AI requests to the owner", async () => {
    world((call) => {
      if (call.name === "/api/v2/ai-activity/events")
        return json({
          items: [
            {
              id: "v-1",
              at: "2026-12-20T10:00:00Z",
              actor_kind: "operator",
              actor_id: "op",
              action: "operator_opened",
              record_id: "r",
              detail: {},
            },
            {
              id: "v-2",
              at: "2026-12-19T10:00:00Z",
              actor_kind: "person",
              actor_id: "u-9",
              action: "exported",
              record_id: null,
              detail: { records: 12 },
            },
          ],
          next_cursor: null,
        });
      return undefined;
    });
    const user = userEvent.setup();
    mount(<AiRecordsPage />);
    await user.click(await screen.findByRole("button", { name: "Who opened them" }));
    const list = within(await screen.findByRole("list", { name: "Access log" }));
    expect(list.getByText("A LedgerMind operator").parentElement).toHaveTextContent(
      "A LedgerMind operator opened a reported request",
    );
    expect(list.getByText(/12 requests/)).toBeVisible();
  });
});

describe("refusals", () => {
  const error = (status: number, code: string, message: string) =>
    new ApiError(status, "conflict", message, code);
  it("are sentences, never codes", () => {
    expect(enterpriseMessage(error(403, "CAPABILITY_NOT_HELD", "x"))).toBe(
      "You can only give what you have yourself.",
    );
    expect(
      enterpriseMessage(error(409, "VERSION_CONFLICT", "the role changed; reload and retry")),
    ).toBe("This changed since you opened it. Close it and try again.");
    expect(enterpriseMessage(error(409, "VERSION_CONFLICT", "a workspace can have 50 keys"))).toBe(
      "A workspace can have 50 keys.",
    );
    expect(
      enterpriseMessage(
        error(
          409,
          "VERSION_CONFLICT",
          "only an undelivered event of an address you still have can be sent again",
        ),
      ),
    ).toMatch(/^Only an undelivered event/);
    expect(enterpriseMessage(new Error("boom"))).toBe("Something went wrong. Try again.");
  });
});
