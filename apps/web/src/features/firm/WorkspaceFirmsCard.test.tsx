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
