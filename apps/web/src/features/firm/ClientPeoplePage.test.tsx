import { cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { resetClientEnvironment, type Firm } from "@finops/api-client";
import { toast } from "@finops/ui/primitives";

import { activeTenantId, clearWorkspace, resolveActiveWorkspace } from "../../lib/active-workspace";
import { ClientPeoplePage } from "./ClientPeoplePage";
import {
  client,
  emptyWorld,
  member,
  mount,
  onPhone,
  OPEN_TENANT,
  serve,
  writes,
  type World,
} from "./testServer";

const PATH = "/app/firm/clients/t-acme";
const BASE = "/api/v2/firm/firms/f1/clients/t-acme";
let world: World;

function seed(role: Firm["firm_role"] = "PARTNER", highest = "CA_PARTNER"): void {
  world.firms = [{ id: "f1", name: "Rao & Co", firm_role: role, clients: 1 }];
  world.clients.f1 = [
    client({ tenant_id: "t-acme", name: "Acme Traders", highest_role: highest, people: 1 }),
  ];
  world.members.f1 = [
    member({ user_id: "u-me", firm_role: role, label: "Meera", you: true }),
    member({ user_id: "u-asha", label: "Asha", clients: 1 }),
    member({ user_id: "u-dev", firm_role: "MANAGER", label: "Dev" }),
  ];
  world.assignments["f1/t-acme"] = [
    { user_id: "u-asha", role: "EXTERNAL_AUDITOR", label: "Asha", firm_role: "STAFF" },
  ];
}

const show = () => mount(<ClientPeoplePage tenantId="t-acme" />, PATH);

async function choose(control: HTMLElement, option: string, user = userEvent.setup()) {
  await user.click(control);
  await user.click(await screen.findByRole("option", { name: option }));
}

beforeEach(() => {
  localStorage.clear();
  world = serve(emptyWorld());
});
afterEach(() => {
  toast.clear();
  clearWorkspace();
  resetClientEnvironment();
  vi.restoreAllMocks();
});

describe("ClientPeoplePage", () => {
  it("lists who from the firm is on the client, with roles in words", async () => {
    seed();
    show();
    const table = within(await screen.findByRole("table", { name: "People on Acme Traders" }));
    const asha = within(table.getByText("Asha").closest("tr") as HTMLElement);
    expect(asha.getByText("Staff")).toBeVisible();
    expect(asha.getByRole("combobox", { name: "Role for Asha" })).toHaveTextContent("Auditor");
    expect(screen.getByRole("heading", { name: "Acme Traders" })).toBeVisible();
    expect(screen.getByText("Highest role").nextElementSibling).toHaveTextContent(
      "Accountant (CA)",
    );
  });

  it("opens the client's workspace at importing its books, only where the person has a role", async () => {
    const user = userEvent.setup();
    seed();
    show();
    await screen.findByRole("table", { name: "People on Acme Traders" });
    expect(screen.queryByRole("button", { name: "Import their books" })).toBeNull();
    cleanup();

    world.clients.f1![0]!.your_role = "FINANCE_MANAGER";
    world.tenants.push({ tenant_id: "t-acme", name: "Acme Traders", role: "FINANCE_MANAGER" });
    resolveActiveWorkspace({
      tenant_mappings: world.tenants,
      active_tenant_context: OPEN_TENANT,
    });
    show();
    await user.click(await screen.findByRole("button", { name: "Import their books" }));
    expect(window.location.pathname).toBe("/app/setup/import");
    expect(activeTenantId()).toBe("t-acme");
  });

  it("assigns a member, offering only people not on the client and roles within its highest", async () => {
    const user = userEvent.setup();
    seed();
    show();
    await user.click(await screen.findByRole("button", { name: "Assign someone" }));
    const dialog = within(screen.getByRole("dialog", { name: "Assign someone" }));

    await user.click(dialog.getByRole("combobox", { name: "Person" }));
    expect(screen.getAllByRole("option").map((option) => option.textContent)).toEqual([
      "Meera (you) · Partner",
      "Dev · Manager",
    ]);
    await user.click(screen.getByRole("option", { name: "Dev · Manager" }));

    // An accountant ceiling admits the auditor and the accountant, nothing else.
    const role = dialog.getByRole("combobox", { name: "Role" });
    expect(role).toHaveTextContent("Accountant (CA)");
    await user.click(role);
    expect(screen.getAllByRole("option").map((option) => option.textContent)).toEqual([
      "Auditor",
      "Accountant (CA)",
    ]);
    await user.click(screen.getByRole("option", { name: "Auditor" }));
    await user.click(dialog.getByRole("button", { name: "Assign" }));

    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(await screen.findByRole("combobox", { name: "Role for Dev" })).toHaveTextContent(
      "Auditor",
    );
    expect(writes(world)).toEqual([
      { method: "PUT", path: `${BASE}/assignments/u-dev`, body: { role: "EXTERNAL_AUDITOR" } },
    ]);
  });

  it("says when a role is above what the client allows", async () => {
    const user = userEvent.setup();
    seed();
    world.failures[`PUT ${BASE}/assignments/u-dev`] = { status: 403 };
    show();
    await user.click(await screen.findByRole("button", { name: "Assign someone" }));
    const dialog = within(screen.getByRole("dialog"));
    await choose(dialog.getByRole("combobox", { name: "Person" }), "Dev · Manager", user);
    await user.click(dialog.getByRole("button", { name: "Assign" }));
    expect(await dialog.findByRole("alert")).toHaveTextContent(
      "That role is above what this client allows.",
    );
  });

  it("says when the person is already in the workspace another way", async () => {
    const user = userEvent.setup();
    seed();
    world.failures[`PUT ${BASE}/assignments/u-dev`] = {
      status: 409,
      message: "that person is already a member of the workspace",
    };
    show();
    await user.click(await screen.findByRole("button", { name: "Assign someone" }));
    const dialog = within(screen.getByRole("dialog"));
    await choose(dialog.getByRole("combobox", { name: "Person" }), "Dev · Manager", user);
    await user.click(dialog.getByRole("button", { name: "Assign" }));
    expect(await dialog.findByRole("alert")).toHaveTextContent(
      "That person is already in this workspace another way.",
    );
  });

  it("changes a role in place, and shows a refusal on the row", async () => {
    const user = userEvent.setup();
    seed("MANAGER");
    show();
    await choose(
      await screen.findByRole("combobox", { name: "Role for Asha" }),
      "Accountant (CA)",
      user,
    );
    await waitFor(() =>
      expect(screen.getByRole("combobox", { name: "Role for Asha" })).toHaveTextContent(
        "Accountant (CA)",
      ),
    );
    expect(writes(world)).toEqual([
      { method: "PUT", path: `${BASE}/assignments/u-asha`, body: { role: "CA_PARTNER" } },
    ]);

    world.failures[`PUT ${BASE}/assignments/u-asha`] = { status: 403 };
    await choose(screen.getByRole("combobox", { name: "Role for Asha" }), "Auditor", user);
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "That role is above what this client allows.",
    );
  });

  it("keeps a role held from before the highest role was lowered, and offers the ones that fit", async () => {
    const user = userEvent.setup();
    seed("PARTNER", "EXTERNAL_AUDITOR");
    world.assignments["f1/t-acme"]![0]!.role = "DATA_ENTRY";
    show();
    await user.click(await screen.findByRole("combobox", { name: "Role for Asha" }));
    expect(screen.getAllByRole("option").map((option) => option.textContent)).toEqual([
      "Auditor",
      "Data entry",
    ]);
  });

  it("removes a person after one line of confirmation", async () => {
    const user = userEvent.setup();
    seed();
    show();
    await user.click(await screen.findByRole("button", { name: "Remove Asha" }));
    const dialog = within(screen.getByRole("dialog", { name: "Remove this person?" }));
    expect(dialog.getByText("Asha loses access to Acme Traders immediately.")).toBeVisible();
    expect(writes(world)).toEqual([]);
    await user.click(dialog.getByRole("button", { name: "Remove" }));
    expect(await screen.findByText("Nobody from the firm is on this client.")).toBeVisible();
    expect(writes(world)).toEqual([
      { method: "DELETE", path: `${BASE}/assignments/u-asha`, body: null },
    ]);
  });

  it("lets a partner end the attachment after one line of confirmation, landing on Clients", async () => {
    const user = userEvent.setup();
    seed("PARTNER");
    show();
    await user.click(await screen.findByRole("button", { name: "End Acme Traders" }));
    const dialog = within(screen.getByRole("dialog", { name: "End Acme Traders?" }));
    expect(dialog.getByText("Everyone from the firm loses access immediately.")).toBeVisible();
    await user.click(dialog.getByRole("button", { name: "End" }));
    await waitFor(() => expect(window.location.pathname).toBe("/app/firm"));
    expect(writes(world)).toEqual([{ method: "DELETE", path: BASE, body: null }]);
  });

  it("gives a manager no End", async () => {
    seed("MANAGER");
    show();
    await screen.findByRole("table", { name: "People on Acme Traders" });
    expect(screen.getByRole("button", { name: "Assign someone" })).toBeVisible();
    expect(screen.queryByRole("button", { name: /^End/ })).toBeNull();
  });

  it("tells staff it is not theirs to see, and asks the server nothing about it", async () => {
    seed("STAFF");
    show();
    expect(
      await screen.findByText("Only a partner or manager can see who is on a client."),
    ).toBeVisible();
    expect(world.calls.some((call) => call.path.endsWith("/assignments"))).toBe(false);
    expect(screen.queryByRole("button", { name: "Assign someone" })).toBeNull();
  });

  it("says when the client is not one of the firm's", async () => {
    const user = userEvent.setup();
    seed();
    mount(<ClientPeoplePage tenantId="t-gone" />, "/app/firm/clients/t-gone");
    expect(await screen.findByText("We couldn’t find that client.")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Clients" }));
    expect(window.location.pathname).toBe("/app/firm");
  });

  it("works from the keyboard: open Assign, leave with Escape, focus returns", async () => {
    const user = userEvent.setup();
    seed();
    show();
    const assign = await screen.findByRole("button", { name: "Assign someone" });
    await waitFor(() => expect(assign).toBeEnabled());
    assign.focus();
    await user.keyboard("{Enter}");
    expect(screen.getByRole("dialog", { name: "Assign someone" })).toBeVisible();
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(assign).toHaveFocus();
  });

  it("keeps the role beside the name on a phone, once, and still changes it", async () => {
    const restore = onPhone();
    try {
      seed();
      show();
      const role = await screen.findByRole("combobox", { name: "Role for Asha" });
      expect(role.closest("td")).toHaveTextContent("Asha");
      expect(screen.queryByRole("columnheader", { name: "Role" })).toBeNull();
      await choose(role, "Accountant (CA)");
      await waitFor(() =>
        expect(writes(world)).toEqual([
          { method: "PUT", path: `${BASE}/assignments/u-asha`, body: { role: "CA_PARTNER" } },
        ]),
      );
    } finally {
      restore();
    }
  });

  it("offers the client's own roles, and shows the one held by name", async () => {
    seed();
    world.ownRoles["t-acme"] = [
      { id: "r-1", name: "Bill clerk", description: null, capabilities: ["bill:draft"] },
    ];
    show();
    const role = await screen.findByRole("combobox", { name: "Role for Asha" });
    await choose(role, "Bill clerk");
    await waitFor(() => expect(role).toHaveTextContent("Bill clerk"));
    expect(writes(world)).toEqual([
      { method: "PUT", path: `${BASE}/assignments/u-asha`, body: { custom_role_id: "r-1" } },
    ]);
    // Back to a built-in role goes the ordinary way.
    await choose(role, "Auditor");
    await waitFor(() => expect(role).toHaveTextContent("Auditor"));
    expect(writes(world)[1]!.body).toEqual({ role: "EXTERNAL_AUDITOR" });
  });
});
