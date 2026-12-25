import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { configureClientEnvironment, resetClientEnvironment } from "@finops/api-client";

import { clearWorkspace, resolveActiveWorkspace } from "../../lib/active-workspace";
import type { InviteLink, Member } from "../suite/api";
import { TeamPanel } from "./TeamPanel";

const TENANT = "team-tenant";
const TOKEN = "tok_secret_value_123";

const OWNER: Member = {
  membership_id: "m-owner",
  user_id: "u-1",
  role: "COMPANY_OWNER",
  granted_scopes: [],
  version: 3,
  label: null,
  is_you: true,
  created_at: "2026-11-01T00:00:00Z",
};
const ASHA: Member = {
  membership_id: "m-asha",
  user_id: "u-2",
  role: "DATA_ENTRY",
  granted_scopes: [],
  version: 5,
  label: "Asha from accounts",
  is_you: false,
  created_at: "2026-11-02T00:00:00Z",
};
const LINK = (over: Partial<InviteLink>): InviteLink => ({
  id: "l-1",
  role: "EXTERNAL_AUDITOR",
  note: "Audit firm",
  status: "PENDING",
  created_at: "2026-11-10T09:00:00Z",
  expires_at: "2026-11-13T09:00:00Z",
  accepted_at: null,
  ...over,
});

interface World {
  members: Member[];
  links: InviteLink[];
  invitable: string[];
  /** Per `METHOD path` status override and body. */
  failures: Record<string, { status: number; body: unknown }>;
  calls: { method: string; path: string; body: unknown }[];
}
let world: World;
let client: QueryClient;

function reply(data: unknown, status = 200) {
  return new Response(JSON.stringify(data), {
    status,
    headers: { "content-type": "application/json" },
  });
}

function install() {
  configureClientEnvironment({
    apiBaseUrl: "http://finance.test",
    getAccessToken: () => "test",
    getTenantId: () => TENANT,
    fetchImpl: vi.fn(async (input: RequestInfo | URL, init: RequestInit = {}) => {
      const path = new URL(String(input)).pathname;
      const method = (init.method ?? "GET").toUpperCase();
      const body = init.body ? JSON.parse(String(init.body)) : null;
      world.calls.push({ method, path, body });
      const failure = world.failures[`${method} ${path}`];
      if (failure) return reply(failure.body, failure.status);
      if (method === "GET" && path.endsWith("/identity/members"))
        return reply({ ok: true, data: { items: world.members } });
      if (method === "GET" && path.endsWith("/identity/invite-links"))
        return reply({
          ok: true,
          data: { items: world.links, invitable_roles: world.invitable },
        });
      if (method === "POST" && path.endsWith("/identity/invite-links"))
        return reply({
          ok: true,
          data: { link: LINK({ id: "l-new", status: "PENDING" }), token: TOKEN },
        });
      if (method === "POST") return reply({ ok: true, data: {} });
      throw new Error(`Unexpected call ${method} ${path}`);
    }) as typeof fetch,
  });
}

function mount() {
  client = new QueryClient({
    defaultOptions: { queries: { retry: false, gcTime: 0 }, mutations: { retry: false } },
  });
  return render(
    <QueryClientProvider client={client}>
      <TeamPanel />
    </QueryClientProvider>,
  );
}

const forbidden = {
  status: 403,
  body: { error: { code: "FORBIDDEN", reason: "capability:entity:manage" } },
};

beforeEach(() => {
  clearWorkspace();
  resolveActiveWorkspace({
    tenant_mappings: [{ tenant_id: TENANT }],
    active_tenant_context: TENANT,
  });
  world = {
    members: [OWNER, ASHA],
    links: [],
    invitable: ["COMPANY_OWNER", "FINANCE_MANAGER", "DATA_ENTRY", "EXTERNAL_AUDITOR", "CA_PARTNER"],
    failures: {},
    calls: [],
  };
  install();
});
afterEach(() => {
  cleanup();
  client?.clear();
  clearWorkspace();
  resetClientEnvironment();
  vi.restoreAllMocks();
});

describe("people", () => {
  it("says which firm a person is here through", async () => {
    world.members = [OWNER, { ...ASHA, firm_id: "f1", firm_name: "Rao & Co" }];
    mount();
    expect(await screen.findByText("Through Rao & Co")).toBeVisible();
    expect(screen.getAllByText(/^Through /)).toHaveLength(1);
  });

  it("lists people by label with role words and a You badge", async () => {
    mount();
    expect(await screen.findByText("Asha from accounts")).toBeVisible();
    // The owner has no label, so the row reads "Member" and carries "You".
    const rows = screen.getAllByRole("listitem");
    const ownerRow = rows.find((row) => within(row).queryByText("You"));
    expect(ownerRow).toBeDefined();
    expect(within(ownerRow as HTMLElement).getByText("Member")).toBeVisible();
    expect(within(ownerRow as HTMLElement).getByRole("combobox")).toHaveTextContent("Owner");
    const ashaRow = rows.find((row) => within(row).queryByText("Asha from accounts"));
    expect(within(ashaRow as HTMLElement).getByRole("combobox")).toHaveTextContent("Data entry");
    // No raw ids or codes are shown.
    expect(screen.queryByText(/COMPANY_OWNER|DATA_ENTRY|m-asha|u-2/)).not.toBeInTheDocument();
  });

  it("shows only a plain sentence when the caller is not an owner", async () => {
    world.failures["GET /api/v2/finance/identity/members"] = forbidden;
    world.failures["GET /api/v2/finance/identity/invite-links"] = forbidden;
    mount();
    expect(await screen.findByText("Only a workspace owner can manage the team.")).toBeVisible();
    expect(screen.queryByRole("button", { name: "Invite someone" })).not.toBeInTheDocument();
    expect(screen.queryByText("People")).not.toBeInTheDocument();
  });

  it("shows a skeleton while loading", () => {
    mount();
    expect(document.querySelector('[data-slot="skeleton"]')).not.toBeNull();
  });

  it("offers a retry when the list cannot load", async () => {
    world.failures["GET /api/v2/finance/identity/members"] = {
      status: 500,
      body: { error: { code: "INTERNAL", reason: "boom" } },
    };
    mount();
    expect(await screen.findByText("We couldn't load the team. Try again.")).toBeVisible();
    delete world.failures["GET /api/v2/finance/identity/members"];
    await userEvent.setup().click(screen.getAllByRole("button", { name: "Try again" })[0]!);
    expect(await screen.findByText("Asha from accounts")).toBeVisible();
  });

  it("changes a role with the row's version", async () => {
    const user = userEvent.setup();
    mount();
    await screen.findByText("Asha from accounts");
    await user.click(screen.getByRole("combobox", { name: "Role for Asha from accounts" }));
    await user.click(await screen.findByRole("option", { name: "Auditor" }));
    await waitFor(() =>
      expect(world.calls).toContainEqual({
        method: "POST",
        path: "/api/v2/finance/identity/members/m-asha/role",
        body: { expected_version: 5, role: "EXTERNAL_AUDITOR" },
      }),
    );
  });

  it("explains a version conflict in words and offers a reload", async () => {
    world.failures["POST /api/v2/finance/identity/members/m-asha/role"] = {
      status: 409,
      body: {
        error: {
          code: "VERSION_CONFLICT",
          reason: "membership changed; reload and retry",
          next_action: "reload and retry",
        },
      },
    };
    const user = userEvent.setup();
    mount();
    await screen.findByText("Asha from accounts");
    await user.click(screen.getByRole("combobox", { name: "Role for Asha from accounts" }));
    await user.click(await screen.findByRole("option", { name: "Finance manager" }));
    expect(
      await screen.findByText("This person's access changed. Reload and try again."),
    ).toBeVisible();
    expect(screen.queryByText(/VERSION_CONFLICT|409/)).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Reload" }));
    await waitFor(() =>
      expect(
        screen.queryByText("This person's access changed. Reload and try again."),
      ).not.toBeInTheDocument(),
    );
  });

  it("says the last owner cannot be demoted", async () => {
    world.failures["POST /api/v2/finance/identity/members/m-owner/role"] = {
      status: 409,
      body: {
        error: { code: "VERSION_CONFLICT", reason: "a workspace must keep at least one owner" },
      },
    };
    const user = userEvent.setup();
    mount();
    await screen.findByText("Asha from accounts");
    await user.click(screen.getByRole("combobox", { name: "Role for Member" }));
    await user.click(await screen.findByRole("option", { name: "Auditor" }));
    expect(await screen.findByText(/must keep at least one owner/)).toBeVisible();
  });

  it("removes a person only after confirming", async () => {
    const user = userEvent.setup();
    mount();
    await screen.findByText("Asha from accounts");
    await user.click(screen.getByRole("button", { name: "Remove Asha from accounts" }));
    const dialog = await screen.findByRole("dialog", { name: "Remove this person?" });
    expect(world.calls.some((call) => call.path.endsWith("/end"))).toBe(false);
    await user.click(within(dialog).getByRole("button", { name: "Remove" }));
    await waitFor(() =>
      expect(world.calls).toContainEqual({
        method: "POST",
        path: "/api/v2/finance/identity/members/m-asha/end",
        body: { expected_version: 5 },
      }),
    );
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  });

  it("keeps the dialog open and explains when the last owner cannot be removed", async () => {
    world.failures["POST /api/v2/finance/identity/members/m-owner/end"] = {
      status: 409,
      body: {
        error: { code: "VERSION_CONFLICT", reason: "a workspace must keep at least one owner" },
      },
    };
    const user = userEvent.setup();
    mount();
    await screen.findByText("Asha from accounts");
    await user.click(screen.getByRole("button", { name: "Remove Member" }));
    const dialog = await screen.findByRole("dialog");
    await user.click(within(dialog).getByRole("button", { name: "Remove" }));
    expect(await within(dialog).findByText(/must keep at least one owner/)).toBeVisible();
    expect(screen.getByText("Asha from accounts")).toBeVisible();
  });

  it("closes the remove dialog with Cancel and sends nothing", async () => {
    const user = userEvent.setup();
    mount();
    await screen.findByText("Asha from accounts");
    await user.click(screen.getByRole("button", { name: "Remove Asha from accounts" }));
    await user.click(await screen.findByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(world.calls.some((call) => call.path.endsWith("/end"))).toBe(false);
  });
});

describe("invite links", () => {
  it("creates a link, shows it once, copies it and drops it on close", async () => {
    const user = userEvent.setup();
    // After setup(): user-event installs its own clipboard stub.
    const writeText = vi.fn<(text: string) => Promise<void>>(async () => undefined);
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
    mount();
    await screen.findByText("Asha from accounts");
    await user.click(screen.getByRole("button", { name: "Invite someone" }));
    const dialog = await screen.findByRole("dialog", { name: "Invite someone" });
    // Least privilege by default.
    expect(within(dialog).getByRole("radio", { name: "Data entry" })).toBeChecked();
    await user.type(within(dialog).getByLabelText("Who is this for?"), "  Ravi, bookkeeper ");
    await user.click(within(dialog).getByRole("combobox", { name: "Link expires" }));
    await user.click(await screen.findByRole("option", { name: "7 days" }));
    await user.click(within(dialog).getByRole("button", { name: "Create link" }));

    const input = (await within(dialog).findByLabelText("Invite link")) as HTMLInputElement;
    expect(input.readOnly).toBe(true);
    expect(input.value).toBe(`${window.location.origin}/app/join?token=${TOKEN}`);
    expect(within(dialog).getByText("Shown once. Single use.")).toBeVisible();
    expect(world.calls).toContainEqual({
      method: "POST",
      path: "/api/v2/finance/identity/invite-links",
      body: { role: "DATA_ENTRY", ttl_hours: 168, note: "Ravi, bookkeeper" },
    });

    await user.click(within(dialog).getByRole("button", { name: "Copy link" }));
    expect(writeText).toHaveBeenCalledWith(input.value);
    expect(await within(dialog).findByText("Copied")).toBeVisible();

    // The token is never kept in the query cache.
    expect(
      JSON.stringify(
        client
          .getQueryCache()
          .getAll()
          .map((q) => q.state.data),
      ),
    ).not.toContain(TOKEN);

    await user.click(within(dialog).getByRole("button", { name: "Done" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(document.body.innerHTML).not.toContain(TOKEN);

    // Reopening gives a fresh form, not the old link.
    await user.click(screen.getByRole("button", { name: "Invite someone" }));
    const again = await screen.findByRole("dialog", { name: "Invite someone" });
    expect(within(again).queryByLabelText("Invite link")).not.toBeInTheDocument();
    expect(within(again).getByRole("button", { name: "Create link" })).toBeVisible();
  });

  it("selects the link when the clipboard is unavailable", async () => {
    const user = userEvent.setup();
    Object.defineProperty(navigator, "clipboard", {
      value: { writeText: vi.fn(async () => Promise.reject(new Error("denied"))) },
      configurable: true,
    });
    mount();
    await screen.findByText("Asha from accounts");
    await user.click(screen.getByRole("button", { name: "Invite someone" }));
    const dialog = await screen.findByRole("dialog");
    await user.click(within(dialog).getByRole("button", { name: "Create link" }));
    await user.click(await within(dialog).findByRole("button", { name: "Copy link" }));
    expect(await within(dialog).findByText(/link is selected/)).toBeVisible();
    expect(within(dialog).queryByText("Copied")).not.toBeInTheDocument();
  });

  it("shows the server's reason and no link when creating fails", async () => {
    world.failures["POST /api/v2/finance/identity/invite-links"] = {
      status: 400,
      body: { error: { code: "BAD_USER_INPUT", reason: "too many open invite links" } },
    };
    const user = userEvent.setup();
    mount();
    await screen.findByText("Asha from accounts");
    await user.click(screen.getByRole("button", { name: "Invite someone" }));
    const dialog = await screen.findByRole("dialog");
    await user.click(within(dialog).getByRole("button", { name: "Create link" }));
    expect(await within(dialog).findByText("Too many open invite links.")).toBeVisible();
    expect(within(dialog).queryByLabelText("Invite link")).not.toBeInTheDocument();
    expect(within(dialog).getByRole("button", { name: "Create link" })).toBeEnabled();
  });

  it("limits roles to what the server lists", async () => {
    world.invitable = ["DATA_ENTRY", "EXTERNAL_AUDITOR"];
    const user = userEvent.setup();
    mount();
    await screen.findByText("Asha from accounts");
    await user.click(screen.getByRole("button", { name: "Invite someone" }));
    const dialog = await screen.findByRole("dialog");
    const roles = within(dialog).getByRole("radiogroup", { name: "Role" });
    expect(within(roles).getByRole("radio", { name: "Auditor" })).toBeVisible();
    expect(within(roles).queryByRole("radio", { name: "Owner" })).not.toBeInTheDocument();
  });

  it("lists links with status words and revokes only pending ones", async () => {
    world.links = [
      LINK({ id: "l-1" }),
      LINK({ id: "l-2", status: "ACCEPTED", note: "Priya", accepted_at: "2026-11-11T10:00:00Z" }),
      LINK({ id: "l-3", status: "REVOKED", note: "Old link" }),
      LINK({ id: "l-4", status: "EXPIRED", note: "Late link" }),
    ];
    const user = userEvent.setup();
    mount();
    const list = await screen.findByRole("list", { name: "Invite links" });
    for (const word of ["Pending", "Accepted", "Revoked", "Expired"])
      expect(within(list).getByText(word)).toBeVisible();
    expect(within(list).getAllByRole("button", { name: /^Revoke/ })).toHaveLength(1);
    await user.click(within(list).getByRole("button", { name: "Revoke link for Audit firm" }));
    await waitFor(() =>
      expect(world.calls).toContainEqual({
        method: "POST",
        path: "/api/v2/finance/identity/invite-links/l-1/revoke",
        body: {},
      }),
    );
  });

  it("shows nothing about links until there is one", async () => {
    mount();
    await waitFor(() =>
      expect(screen.getByRole("button", { name: "Invite someone" })).toBeEnabled(),
    );
    expect(screen.queryByText("Invite links")).not.toBeInTheDocument();
    expect(screen.queryByText("No invite links yet.")).not.toBeInTheDocument();
  });

  it("keeps links that were used or ended behind one disclosure", async () => {
    const user = userEvent.setup();
    world.links = [LINK({ id: "l-2", status: "ACCEPTED", note: "Old link" })];
    mount();
    expect(screen.queryByRole("list", { name: "Invite links" })).not.toBeInTheDocument();
    await user.click(await screen.findByRole("button", { name: "Invite links" }));
    expect(await screen.findByRole("list", { name: "Invite links" })).toBeVisible();
  });

  it("shows a revoke failure inline", async () => {
    world.links = [LINK({ id: "l-1" })];
    world.failures["POST /api/v2/finance/identity/invite-links/l-1/revoke"] = {
      status: 500,
      body: { error: { code: "INTERNAL", reason: "boom" } },
    };
    const user = userEvent.setup();
    mount();
    await user.click(await screen.findByRole("button", { name: /^Revoke/ }));
    expect(await screen.findByText("Something went wrong. Try again.")).toBeVisible();
  });
});
