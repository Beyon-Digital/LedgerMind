import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { resetClientEnvironment } from "@finops/api-client";
import { toast } from "@finops/ui/primitives";

import { clearWorkspace } from "../../lib/active-workspace";
import { OPEN_TENANT, emptyWorld, mount, serve, writes, type World } from "./testServer";
import { WorkspaceFirmsCard } from "./WorkspaceFirmsCard";

const CLIENT = `/api/v2/firm/firms/f1/clients/${OPEN_TENANT}`;
let world: World;

function attached(): void {
  world.firms = [{ id: "f1", name: "Rao & Co", firm_role: "PARTNER", clients: 1 }];
  world.clients.f1 = [
    {
      tenant_id: OPEN_TENANT,
      name: "Open books",
      highest_role: "FINANCE_MANAGER",
      attached_at: "2026-12-01T00:00:00Z",
      your_role: null,
      people: 3,
      summary: null,
    },
  ];
  world.workspaceFirms[OPEN_TENANT] = [
    {
      firm_id: "f1",
      name: "Rao & Co",
      highest_role: "FINANCE_MANAGER",
      attached_at: "2026-12-01T00:00:00Z",
      people: 3,
      direct: [],
    },
  ];
}

const show = () => mount(<WorkspaceFirmsCard />, "/app/settings?tab=team");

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

describe("WorkspaceFirmsCard", () => {
  it("shows the owner each attached firm, its people and its highest role in words", async () => {
    attached();
    show();
    const card = within(await screen.findByRole("region", { name: "Firm" }));
    expect(card.getByText("Rao & Co")).toBeVisible();
    expect(card.getByText("3 people")).toBeVisible();
    expect(card.getByRole("combobox", { name: "Highest role for Rao & Co" })).toHaveTextContent(
      "Finance manager",
    );
  });

  it("changes the highest role, never offering the owner's", async () => {
    const user = userEvent.setup();
    attached();
    show();
    await user.click(await screen.findByRole("combobox", { name: "Highest role for Rao & Co" }));
    expect(screen.getAllByRole("option").map((option) => option.textContent)).toEqual([
      "Finance manager",
      "Data entry",
      "Auditor",
      "Accountant (CA)",
    ]);
    await user.click(screen.getByRole("option", { name: "Auditor" }));
    await waitFor(() =>
      expect(screen.getByRole("combobox", { name: "Highest role for Rao & Co" })).toHaveTextContent(
        "Auditor",
      ),
    );
    expect(writes(world)).toEqual([
      { method: "PATCH", path: CLIENT, body: { highest_role: "EXTERNAL_AUDITOR" } },
    ]);
  });

  it("says a refused change as a sentence on the firm's row", async () => {
    const user = userEvent.setup();
    attached();
    world.failures[`PATCH ${CLIENT}`] = { status: 403 };
    show();
    await user.click(await screen.findByRole("combobox", { name: "Highest role for Rao & Co" }));
    await user.click(screen.getByRole("option", { name: "Auditor" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "Only the workspace owner can do that.",
    );
  });

  it("ends a firm after one line of confirmation, and the card goes with the last firm", async () => {
    const user = userEvent.setup();
    attached();
    show();
    await user.click(await screen.findByRole("button", { name: "End Rao & Co" }));
    const dialog = within(screen.getByRole("dialog", { name: "End Rao & Co?" }));
    expect(dialog.getByText("Its people lose access to this workspace immediately.")).toBeVisible();
    expect(writes(world)).toEqual([]);
    await user.click(dialog.getByRole("button", { name: "End" }));
    await waitFor(() => expect(screen.queryByRole("region", { name: "Firm" })).toBeNull());
    expect(writes(world)).toEqual([{ method: "DELETE", path: CLIENT, body: null }]);
  });

  it("keeps the firm when ending is refused, and says why", async () => {
    const user = userEvent.setup();
    attached();
    world.failures[`DELETE ${CLIENT}`] = { status: 404 };
    show();
    await user.click(await screen.findByRole("button", { name: "End Rao & Co" }));
    const dialog = within(screen.getByRole("dialog"));
    await user.click(dialog.getByRole("button", { name: "End" }));
    expect(await dialog.findByRole("alert")).toHaveTextContent(
      "We couldn’t find that. It may have been removed.",
    );
  });

  it("lists the firm's people the owner let in, who stay when it ends, and removes one", async () => {
    const user = userEvent.setup();
    attached();
    world.workspaceFirms[OPEN_TENANT]![0]!.direct = [
      { membership_id: "m-7", user_id: "u-7", role: "DATA_ENTRY" },
    ];
    world.workspaceMembers = [
      {
        membership_id: "m-7",
        user_id: "u-7",
        role: "DATA_ENTRY",
        granted_scopes: [],
        version: 3,
        label: "Meera, audit help",
        is_you: false,
        created_at: "2026-12-02T00:00:00Z",
      },
    ];
    show();
    const list = within(
      await screen.findByRole("list", { name: "People of Rao & Co you let in yourself" }),
    );
    expect(await list.findByText("Meera, audit help")).toBeVisible();
    expect(list.getByText("Data entry · since Dec 2, 2026")).toBeVisible();

    await user.click(screen.getByRole("button", { name: "End Rao & Co" }));
    expect(screen.getByRole("dialog")).toHaveTextContent("The person you let in yourself stays.");
    await user.click(screen.getByRole("button", { name: "Cancel" }));

    await user.click(await screen.findByRole("button", { name: "Remove Meera, audit help" }));
    await user.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Remove" }));
    await waitFor(() =>
      expect(screen.queryByRole("list", { name: /you let in yourself/ })).toBeNull(),
    );
    expect(screen.getByText("Rao & Co")).toBeVisible();
    expect(writes(world)).toEqual([
      {
        method: "POST",
        path: "/api/v2/finance/identity/members/m-7/end",
        body: { expected_version: 3 },
      },
    ]);
  });

  it("draws nothing when no firm is attached", async () => {
    world.workspaceFirms[OPEN_TENANT] = [];
    show();
    await waitFor(() =>
      expect(
        world.calls.some((call) => call.path.endsWith(`/workspaces/${OPEN_TENANT}/firms`)),
      ).toBe(true),
    );
    expect(screen.queryByRole("region")).toBeNull();
    expect(document.body.textContent).toBe("");
  });

  it("draws nothing for someone who is not the owner, and asks once", async () => {
    // No entry for the workspace: the stand-in answers 403, as the server does.
    show();
    await waitFor(() => expect(world.calls).toHaveLength(1));
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(world.calls).toHaveLength(1);
    expect(document.body.textContent).toBe("");
  });

  it("says so when the firms could not be read", async () => {
    const user = userEvent.setup();
    attached();
    world.failures[`GET /api/v2/firm/workspaces/${OPEN_TENANT}/firms`] = { status: 500 };
    show();
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "We couldn’t load the firms attached to this workspace.",
    );
    await user.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByRole("region", { name: "Firm" })).toBeVisible();
  });

  it("works from the keyboard: End opens with Enter, Escape closes, focus returns", async () => {
    const user = userEvent.setup();
    attached();
    show();
    const end = await screen.findByRole("button", { name: "End Rao & Co" });
    end.focus();
    await user.keyboard("{Enter}");
    expect(screen.getByRole("dialog", { name: "End Rao & Co?" })).toBeVisible();
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(end).toHaveFocus();
  });
});
