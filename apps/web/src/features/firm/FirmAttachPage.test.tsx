import { StrictMode } from "react";
import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { resetClientEnvironment } from "@finops/api-client";

import { clearWorkspace } from "../../lib/active-workspace";
import { consumeAuthReturnPath, rememberAuthReturnPath } from "../../lib/auth";
import { FirmAttachPage } from "./FirmAttachPage";
import { emptyWorld, mount, serve, writes, type World } from "./testServer";

const PATH = "/app/firm/attach?token=lmf_c1";
const ACCEPT = "/api/v2/firm/client-links/lmf_c1/accept";
let world: World;

beforeEach(() => {
  localStorage.clear();
  sessionStorage.clear();
  world = emptyWorld();
  world.clientLinks.lmf_c1 = { id: "f1", name: "Rao & Co" };
  world.tenants = [
    { tenant_id: "tenant-open", name: "Open books", role: "COMPANY_OWNER" },
    { tenant_id: "t-two", name: "Second company", role: "COMPANY_OWNER" },
    { tenant_id: "t-staff", name: "Not mine", role: "FINANCE_MANAGER" },
    {
      tenant_id: "t-firm",
      name: "Through a firm",
      role: "COMPANY_OWNER",
      firm: { id: "f9", name: "Other firm" },
    },
  ];
  serve(world);
});
afterEach(() => {
  clearWorkspace();
  resetClientEnvironment();
  vi.restoreAllMocks();
});

describe("FirmAttachPage", () => {
  it("names the firm, offers the owner's own workspaces and attaches with the chosen highest role", async () => {
    const user = userEvent.setup();
    mount(
      <StrictMode>
        <FirmAttachPage />
      </StrictMode>,
      PATH,
    );
    expect(await screen.findByRole("heading", { name: "Rao & Co" })).toBeVisible();
    // The open workspace is theirs, so it is the one offered first.
    const workspace = await screen.findByRole("combobox", { name: "Workspace" });
    expect(workspace).toHaveTextContent("Open books");
    await user.click(workspace);
    expect(screen.getAllByRole("option").map((option) => option.textContent)).toEqual([
      "Open books",
      "Second company",
    ]);
    await user.click(screen.getByRole("option", { name: "Second company" }));

    // The highest role in words; never the owner's.
    const roles = within(screen.getByRole("radiogroup", { name: "Highest role" }));
    expect(roles.getAllByRole("radio").map((radio) => radio.textContent)).toEqual([
      "Finance manager",
      "Data entry",
      "Auditor",
      "Accountant (CA)",
    ]);
    expect(roles.getByRole("radio", { name: "Finance manager" })).toBeChecked();
    await user.click(roles.getByRole("radio", { name: "Accountant (CA)" }));
    // Looking the link up spent nothing.
    expect(writes(world)).toEqual([]);

    await user.click(screen.getByRole("button", { name: "Attach" }));
    expect(await screen.findByRole("heading", { name: "Rao & Co is attached" })).toBeVisible();
    expect(screen.getByText("Second company")).toBeVisible();
    expect(writes(world)).toEqual([
      { method: "POST", path: ACCEPT, body: { tenant_id: "t-two", highest_role: "CA_PARTNER" } },
    ]);
    // The spent token is out of the address bar.
    expect(window.location.search).toBe("");

    await user.click(screen.getByRole("button", { name: "Go to Home" }));
    expect(window.location.pathname).toBe("/app/home");
  });

  it("says a used, expired or withdrawn link is dead, with no retry", async () => {
    delete world.clientLinks.lmf_c1;
    mount(<FirmAttachPage />, PATH);
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "This link has already been used, has expired or was withdrawn. Ask for a new one.",
    );
    expect(screen.queryByRole("button", { name: "Try again" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Attach" })).toBeNull();
  });

  it("offers a retry when the link could not be checked", async () => {
    const user = userEvent.setup();
    world.failures["GET /api/v2/firm/client-links/lmf_c1"] = { status: 500 };
    mount(<FirmAttachPage />, PATH);
    expect(await screen.findByRole("alert")).toHaveTextContent("Something went wrong. Try again.");
    await user.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByRole("heading", { name: "Rao & Co" })).toBeVisible();
  });

  it("says each refusal of Attach as a sentence and keeps the form", async () => {
    const user = userEvent.setup();
    world.failures[`POST ${ACCEPT}`] = { status: 403 };
    mount(<FirmAttachPage />, PATH);
    await user.click(await screen.findByRole("button", { name: "Attach" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "We couldn’t attach the firm. The link may have been used or expired, or that workspace is not yours.",
    );

    world.failures[`POST ${ACCEPT}`] = {
      status: 409,
      message: "this firm is already attached to the workspace",
    };
    await user.click(screen.getByRole("button", { name: "Attach" }));
    await waitFor(() =>
      expect(screen.getByRole("alert")).toHaveTextContent(
        "This firm is already attached to that workspace.",
      ),
    );
    expect(screen.getByRole("combobox", { name: "Workspace" })).toBeVisible();
  });

  it.each([
    ["NOT_WORKSPACE_OWNER", "You don’t own that workspace. Choose another."],
    ["FIRM_LINK_NOT_USABLE", "This link has already been used, has expired or was withdrawn."],
    ["FIRM_LINK_WRONG_KIND", "This link invites a person to join a firm."],
  ])("says which thing went wrong when the server names it: %s", async (code, words) => {
    const user = userEvent.setup();
    world.failures[`POST ${ACCEPT}`] = { status: 403, code };
    mount(<FirmAttachPage />, PATH);
    await user.click(await screen.findByRole("button", { name: "Attach" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(words);
  });

  it("takes an invite opened here to the page that joins, with its token", async () => {
    const user = userEvent.setup();
    world.failures["GET /api/v2/firm/client-links/lmf_c1"] = {
      status: 403,
      code: "FIRM_LINK_WRONG_KIND",
    };
    mount(<FirmAttachPage />, PATH);
    await user.click(await screen.findByRole("button", { name: "Join the firm" }));
    expect(window.location.pathname + window.location.search).toBe("/app/firm/join?token=lmf_c1");
  });

  it("tells someone who owns no workspace that there is nothing to attach", async () => {
    world.tenants = [{ tenant_id: "tenant-open", name: "Open books", role: "DATA_ENTRY" }];
    mount(<FirmAttachPage />, PATH);
    expect(
      await screen.findByText(
        "Only a workspace’s owner can attach a firm, and you do not own one.",
      ),
    ).toBeVisible();
    expect(screen.queryByRole("button", { name: "Attach" })).toBeNull();
  });

  it("says an address with no token is incomplete and asks the server nothing", async () => {
    mount(<FirmAttachPage />, "/app/firm/attach");
    expect(
      await screen.findByText("This link is incomplete. Ask the firm for a new one."),
    ).toBeVisible();
    expect(world.calls.filter((call) => call.path.includes("client-links"))).toEqual([]);
  });

  it("keeps the token through sign-in, as the return path", () => {
    rememberAuthReturnPath(PATH);
    expect(consumeAuthReturnPath()).toBe(PATH);
  });

  it("chooses the highest role from the keyboard", async () => {
    const user = userEvent.setup();
    mount(<FirmAttachPage />, PATH);
    const first = await screen.findByRole("radio", { name: "Finance manager" });
    first.focus();
    // Held, as a real key press is while focus moves: the group checks the
    // radio it lands on only while an arrow key is down.
    await user.keyboard("{ArrowRight>}");
    await waitFor(() => expect(screen.getByRole("radio", { name: "Data entry" })).toBeChecked());
    expect(screen.getByRole("radio", { name: "Data entry" })).toHaveFocus();
    await user.keyboard("{/ArrowRight}");
  });
});
