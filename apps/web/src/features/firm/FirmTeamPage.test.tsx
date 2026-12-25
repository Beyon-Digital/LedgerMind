import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { resetClientEnvironment, type Firm } from "@finops/api-client";
import { toast } from "@finops/ui/primitives";

import { clearWorkspace } from "../../lib/active-workspace";
import { FirmTeamPage } from "./FirmTeamPage";
import { emptyWorld, link, member, mount, onPhone, serve, writes, type World } from "./testServer";

const MEMBERS = "/api/v2/firm/firms/f1/members";
let world: World;

function seed(role: Firm["firm_role"] = "PARTNER"): void {
  world.firms = [{ id: "f1", name: "Rao & Co", firm_role: role, clients: 4 }];
  world.members.f1 = [
    member({ user_id: "u-me", firm_role: role, label: null, you: true, clients: 2 }),
    member({ user_id: "u-asha", firm_role: "STAFF", label: "Asha Verma", clients: 3 }),
  ];
}

const show = () => mount(<FirmTeamPage />, "/app/firm/team");
const rowOf = (name: string): HTMLElement => screen.getByText(name).closest("tr") as HTMLElement;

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

describe("FirmTeamPage", () => {
  it("lists members with their firm role, the name on their link and their client count", async () => {
    seed();
    show();
    await screen.findByRole("table", { name: "Rao & Co team" });
    const asha = within(rowOf("Asha Verma"));
    expect(asha.getByRole("combobox", { name: "Firm role for Asha Verma" })).toHaveTextContent(
      "Staff",
    );
    expect(asha.getByText("3")).toBeVisible();
    // No name was given on the caller's own link.
    const me = within(rowOf("Member"));
    expect(me.getByText("You")).toBeVisible();
    expect(me.getByRole("combobox", { name: "Firm role for Member" })).toHaveTextContent("Partner");
  });

  it("invites with a role, a name and an expiry, and shows the link once", async () => {
    const user = userEvent.setup();
    const copied = vi.spyOn(navigator.clipboard, "writeText").mockResolvedValue();
    seed();
    show();
    await user.click(await screen.findByRole("button", { name: "Invite someone" }));
    const dialog = within(screen.getByRole("dialog", { name: "Invite someone" }));
    // The name is how the firm will know this person: no name, no link.
    expect(dialog.getByRole("button", { name: "Create link" })).toBeDisabled();
    await user.type(dialog.getByLabelText("Name"), " Dev Shah ");
    await user.click(dialog.getByRole("combobox", { name: "Firm role" }));
    await user.click(screen.getByRole("option", { name: "Manager" }));
    await user.click(dialog.getByRole("combobox", { name: "Link expires" }));
    await user.click(screen.getByRole("option", { name: "7 days" }));
    await user.click(dialog.getByRole("button", { name: "Create link" }));

    const url = `${window.location.origin}/app/firm/join?token=lmf_member_once`;
    expect(await dialog.findByLabelText("Invite link")).toHaveValue(url);
    expect(dialog.getByText("Shown once. Single use.")).toBeVisible();
    expect(writes(world)).toEqual([
      {
        method: "POST",
        path: "/api/v2/firm/firms/f1/links",
        body: { kind: "MEMBER", firm_role: "MANAGER", note: "Dev Shah", ttl_hours: 168 },
      },
    ]);
    await user.click(dialog.getByRole("button", { name: "Copy link" }));
    expect(copied).toHaveBeenCalledWith(url);

    // Closed and reopened: the token is gone and the form is back.
    await user.click(dialog.getByRole("button", { name: "Done" }));
    await user.click(screen.getByRole("button", { name: "Invite someone" }));
    expect(screen.queryByLabelText("Invite link")).toBeNull();
    expect(screen.getByLabelText("Name")).toHaveValue("");
    expect(JSON.stringify(localStorage)).not.toContain("lmf_member_once");
  });

  it("selects the link for the keyboard when the clipboard is refused", async () => {
    const user = userEvent.setup();
    vi.spyOn(navigator.clipboard, "writeText").mockRejectedValue(new Error("denied"));
    seed();
    show();
    await user.click(await screen.findByRole("button", { name: "Invite someone" }));
    await user.type(screen.getByLabelText("Name"), "Dev");
    await user.click(screen.getByRole("button", { name: "Create link" }));
    await user.click(await screen.findByRole("button", { name: "Copy link" }));
    expect(
      await screen.findByText("The link is selected. Copy it with your keyboard."),
    ).toBeVisible();
    expect(screen.getByLabelText("Invite link")).toHaveFocus();
  });

  it("changes a firm role", async () => {
    const user = userEvent.setup();
    seed();
    show();
    await user.click(await screen.findByRole("combobox", { name: "Firm role for Asha Verma" }));
    await user.click(screen.getByRole("option", { name: "Manager" }));
    await waitFor(() =>
      expect(screen.getByRole("combobox", { name: "Firm role for Asha Verma" })).toHaveTextContent(
        "Manager",
      ),
    );
    expect(writes(world)).toEqual([
      { method: "PATCH", path: `${MEMBERS}/u-asha`, body: { role: "MANAGER" } },
    ]);
  });

  it("says why the last partner cannot be demoted", async () => {
    const user = userEvent.setup();
    seed();
    world.failures[`PATCH ${MEMBERS}/u-me`] = {
      status: 409,
      message: "a firm needs at least one partner",
    };
    show();
    await user.click(await screen.findByRole("combobox", { name: "Firm role for Member" }));
    await user.click(screen.getByRole("option", { name: "Staff" }));
    expect(await within(rowOf("Member")).findByRole("alert")).toHaveTextContent(
      "A firm needs at least one partner. Make someone else a partner first.",
    );
    expect(screen.getByRole("combobox", { name: "Firm role for Member" })).toHaveTextContent(
      "Partner",
    );
  });

  it("removes a member after one line of confirmation", async () => {
    const user = userEvent.setup();
    seed();
    show();
    await user.click(await screen.findByRole("button", { name: "Remove Asha Verma" }));
    const dialog = within(screen.getByRole("dialog", { name: "Remove this person?" }));
    expect(
      dialog.getByText("Asha Verma loses access to every client of the firm immediately."),
    ).toBeVisible();
    expect(writes(world)).toEqual([]);
    await user.click(dialog.getByRole("button", { name: "Remove" }));
    await waitFor(() => expect(screen.queryByText("Asha Verma")).toBeNull());
    expect(writes(world)).toEqual([{ method: "DELETE", path: `${MEMBERS}/u-asha`, body: null }]);
  });

  it("says why the last partner cannot be removed, and keeps them", async () => {
    const user = userEvent.setup();
    seed();
    world.failures[`DELETE ${MEMBERS}/u-me`] = {
      status: 409,
      message: "a firm needs at least one partner",
    };
    show();
    await user.click(await screen.findByRole("button", { name: "Remove Member" }));
    const dialog = within(screen.getByRole("dialog"));
    await user.click(dialog.getByRole("button", { name: "Remove" }));
    expect(await dialog.findByRole("alert")).toHaveTextContent(
      "A firm needs at least one partner. Make someone else a partner first.",
    );
    await user.click(dialog.getByRole("button", { name: "Cancel" }));
    expect(rowOf("Member")).toBeVisible();
  });

  it.each(["MANAGER", "STAFF"] as const)(
    "lets a %s read the team and change nothing",
    async (role) => {
      seed(role);
      show();
      await screen.findByRole("table", { name: "Rao & Co team" });
      expect(within(rowOf("Asha Verma")).getByText("Staff")).toBeVisible();
      expect(screen.queryByRole("button", { name: "Invite someone" })).toBeNull();
      expect(screen.queryByRole("combobox")).toBeNull();
      expect(screen.queryByRole("button", { name: /^Remove/ })).toBeNull();
    },
  );

  it("works from the keyboard: Invite opens with Enter, Escape closes, focus returns", async () => {
    const user = userEvent.setup();
    seed();
    show();
    const invite = await screen.findByRole("button", { name: "Invite someone" });
    invite.focus();
    await user.keyboard("{Enter}");
    const dialog = screen.getByRole("dialog", { name: "Invite someone" });
    expect(dialog).toBeVisible();
    // Focus is held inside the dialog.
    expect(dialog.contains(document.activeElement)).toBe(true);
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(invite).toHaveFocus();
  });

  it("sends someone in no firm to Clients", async () => {
    const user = userEvent.setup();
    show();
    expect(await screen.findByText("You are not in a firm yet.")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Clients" }));
    expect(window.location.pathname).toBe("/app/firm");
  });

  it("lists the invites still open, and withdraws one", async () => {
    const user = userEvent.setup();
    seed();
    world.links.f1 = [
      link({ id: "l1", note: "Dev Shah", firm_role: "MANAGER" }),
      link({ id: "l2", kind: "CLIENT", note: "Acme" }),
    ];
    show();
    const open = await screen.findByRole("region", { name: "Open links" });
    expect(open).toHaveTextContent("Dev Shah");
    expect(open).toHaveTextContent("Manager · Made Dec 24");
    // A client link is not a person's invite.
    expect(open).not.toHaveTextContent("Acme");
    await user.click(within(open).getByRole("button", { name: "Withdraw Dev Shah" }));
    await waitFor(() => expect(screen.queryByRole("region", { name: "Open links" })).toBeNull());
    expect(writes(world)).toEqual([
      { method: "DELETE", path: "/api/v2/firm/firms/f1/links/l1", body: null },
    ]);
  });

  it("says a link was used meanwhile, and drops it", async () => {
    const user = userEvent.setup();
    seed();
    world.links.f1 = [link({ id: "l1", note: "Dev Shah" })];
    show();
    const withdraw = await screen.findByRole("button", { name: "Withdraw Dev Shah" });
    world.links.f1 = [];
    await user.click(withdraw);
    expect(await screen.findByRole("alert")).toHaveTextContent("That link is no longer open.");
    await waitFor(() => expect(screen.queryByText("Dev Shah")).toBeNull());
  });

  it("does not ask for links as staff, who may not see them", async () => {
    seed("STAFF");
    show();
    await screen.findByRole("table", { name: "Rao & Co team" });
    expect(world.calls.some((call) => call.path.endsWith("/links"))).toBe(false);
  });

  it("keeps the firm role beside the name on a phone", async () => {
    const restore = onPhone();
    try {
      seed();
      show();
      const role = await screen.findByRole("combobox", { name: "Firm role for Asha Verma" });
      expect(role.closest("td")).toHaveTextContent("Asha Verma");
      expect(screen.queryByRole("columnheader", { name: "Firm role" })).toBeNull();
      expect(screen.getByRole("button", { name: "Remove Asha Verma" })).toBeVisible();
    } finally {
      restore();
    }
  });
});
