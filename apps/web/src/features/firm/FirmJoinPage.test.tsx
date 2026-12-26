import { StrictMode } from "react";
import { screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { resetClientEnvironment } from "@finops/api-client";
import { toast } from "@finops/ui/primitives";

import { clearWorkspace } from "../../lib/active-workspace";
import { consumeAuthReturnPath, rememberAuthReturnPath } from "../../lib/auth";
import { useIsFirmMember } from "./api";
import { FirmJoinPage } from "./FirmJoinPage";
import { emptyWorld, mount, serve, writes, type World } from "./testServer";

const PATH = "/app/firm/join?token=lmf_m1";
const ACCEPT = "/api/v2/firm/member-links/lmf_m1/accept";
let world: World;

/** Stands in for the menu, which shows Clients only to a firm member. */
function Menu(): React.JSX.Element {
  return <p>{useIsFirmMember() ? "Clients is in the menu" : "No Clients in the menu"}</p>;
}

beforeEach(() => {
  localStorage.clear();
  sessionStorage.clear();
  world = emptyWorld();
  world.memberLinks.lmf_m1 = { id: "f1", name: "Rao & Co", firm_role: "STAFF" };
  serve(world);
});
afterEach(() => {
  toast.clear();
  clearWorkspace();
  resetClientEnvironment();
  vi.restoreAllMocks();
});

describe("FirmJoinPage", () => {
  it("accepts the link once (even under StrictMode) and lands on Clients as a member", async () => {
    mount(
      <StrictMode>
        <Menu />
        <FirmJoinPage />
      </StrictMode>,
      PATH,
    );
    expect(screen.getByRole("status")).toHaveTextContent("Checking your invitation");
    expect(screen.getByText("No Clients in the menu")).toBeVisible();
    await waitFor(() => expect(window.location.pathname).toBe("/app/firm"));
    // The spent token is out of the address bar.
    expect(window.location.search).toBe("");
    expect(writes(world)).toEqual([{ method: "POST", path: ACCEPT, body: null }]);
    // The list the menu reads was read again, and now has the firm.
    expect(await screen.findByText("Clients is in the menu")).toBeVisible();
  });

  it("says a used, expired or withdrawn link is dead and offers no retry", async () => {
    delete world.memberLinks.lmf_m1;
    mount(<FirmJoinPage />, PATH);
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "This link has already been used, has expired or was withdrawn. Ask for a new one.",
    );
    expect(screen.queryByRole("button", { name: "Try again" })).toBeNull();
    expect(window.location.pathname).toBe("/app/firm/join");
    expect(screen.getByRole("button", { name: "Go to Home" })).toBeVisible();
  });

  it("takes a client link opened here to the page that attaches, with its token", async () => {
    const user = userEvent.setup();
    world.failures[`POST ${ACCEPT}`] = { status: 403, code: "FIRM_LINK_WRONG_KIND" };
    mount(<FirmJoinPage />, PATH);
    expect(await screen.findByText("This link attaches a firm to a workspace.")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Attach the firm" }));
    expect(window.location.pathname + window.location.search).toBe("/app/firm/attach?token=lmf_m1");
  });

  it("offers a retry after a failure that cannot have spent the link", async () => {
    const user = userEvent.setup();
    world.failures[`POST ${ACCEPT}`] = { status: 500 };
    mount(<FirmJoinPage />, PATH);
    expect(await screen.findByRole("alert")).toHaveTextContent("Something went wrong. Try again.");
    await user.click(screen.getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(window.location.pathname).toBe("/app/firm"));
    expect(writes(world)).toHaveLength(2);
  });

  it("says an address with no token is incomplete and sends nothing", async () => {
    mount(<FirmJoinPage />, "/app/firm/join");
    expect(
      await screen.findByText("This link is incomplete. Ask a partner for a new one."),
    ).toBeVisible();
    expect(writes(world)).toEqual([]);
  });

  it("keeps the token through sign-in, as the return path", () => {
    rememberAuthReturnPath(PATH);
    expect(consumeAuthReturnPath()).toBe(PATH);
  });
});
