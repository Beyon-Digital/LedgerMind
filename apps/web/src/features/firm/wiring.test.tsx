//! The firm screens' place in the app: the menu entry only firm members get,
//! the addresses, and where Back goes from each sub screen.

import { renderHook, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { resetClientEnvironment } from "@finops/api-client";

import { parentScreen, showsBack } from "../../app/back";
import { CLIENTS, HOME, MENU_PATHS, placeOf, searchablePages, sectionsFor } from "../../app/nav";
import { RoutePage } from "../../app/routes";
import { useSections } from "../../app/useSections";
import { clearWorkspace } from "../../lib/active-workspace";
import { firmKeys } from "./api";
import { client, emptyWorld, member, mount, serve, type World } from "./testServer";

let world: World;

beforeEach(() => {
  localStorage.clear();
  world = serve(emptyWorld());
});
afterEach(() => {
  clearWorkspace();
  resetClientEnvironment();
  vi.restoreAllMocks();
});

function sections() {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return renderHook(() => useSections(), {
    wrapper: ({ children }) => (
      <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>
    ),
  });
}

describe("the Clients menu entry", () => {
  it("is above Home for a firm member and absent for everyone else", () => {
    expect(sectionsFor("IN", true).slice(0, 2)).toEqual([CLIENTS, HOME]);
    expect(sectionsFor("IN").some((section) => section.id === "clients")).toBe(false);
    expect(sectionsFor(undefined, false)[0]).toBe(HOME);
    expect(CLIENTS).toMatchObject({ label: "Clients", href: "/app/firm" });
  });

  it("appears once the server lists a firm for the person", async () => {
    world.firms = [{ id: "f1", name: "Rao & Co", firm_role: "STAFF", clients: 0 }];
    const { result } = sections();
    expect(result.current[0]).toBe(HOME);
    await waitFor(() => expect(result.current[0]).toBe(CLIENTS));
    expect(result.current[1]).toBe(HOME);
  });

  it("stays out of the menu for someone in no firm, and when the firms cannot be read", async () => {
    const none = sections();
    await waitFor(() =>
      expect(world.calls.some((call) => call.path === "/api/v2/firm/firms")).toBe(true),
    );
    expect(none.result.current.some((section) => section.id === "clients")).toBe(false);

    world.calls.length = 0;
    world.failures["GET /api/v2/firm/firms"] = { status: 404, sticky: true };
    const refused = sections();
    await waitFor(() =>
      expect(world.calls.some((call) => call.path === "/api/v2/firm/firms")).toBe(true),
    );
    expect(refused.result.current.some((section) => section.id === "clients")).toBe(false);
  });

  it("keeps the firm list for the session, not for one workspace", () => {
    expect(firmKeys.firms()).toEqual(["session", "firm", "firms"]);
  });

  it("is found by page search only when the menu has it", () => {
    const labels = (firm: boolean) => searchablePages(sectionsFor("IN", firm)).map((p) => p.label);
    expect(labels(true)).toContain("Clients");
    expect(labels(false)).not.toContain("Clients");
  });
});

describe("where the firm screens sit", () => {
  it("places every firm address under Clients", () => {
    for (const path of [
      "/app/firm",
      "/app/firm/team",
      "/app/firm/inbox",
      "/app/firm/templates",
      "/app/firm/clients/t1",
      "/app/firm/attach",
    ]) {
      expect(placeOf(path)?.section.id, path).toBe("clients");
    }
    expect(placeOf("/app/firm")?.exact).toBe(true);
    expect(MENU_PATHS.has("/app/firm")).toBe(true);
  });

  it("gives each sub screen a Back that goes to Clients, and Clients none on a wide screen", () => {
    for (const path of ["/app/firm/team", "/app/firm/inbox", "/app/firm/clients/t1"]) {
      expect(showsBack(path, "", false), path).toBe(true);
      expect(showsBack(path, "", true), path).toBe(true);
      expect(parentScreen(path), path).toBe("/app/firm");
    }
    expect(showsBack("/app/firm", "", false)).toBe(false);
    // A phone's only screens without Back are its bottom bar's.
    expect(showsBack("/app/firm", "", true)).toBe(true);
    expect(parentScreen("/app/firm")).toBe(HOME.href);
  });
});

// Each page's code is fetched when it is first opened, which a busy machine can
// take a few seconds over.
const FETCHED = { timeout: 15_000 };

describe("the firm addresses", { timeout: 20_000 }, () => {
  beforeEach(() => {
    world.firms = [{ id: "f1", name: "Rao & Co", firm_role: "PARTNER", clients: 1 }];
    world.clients.f1 = [client({ tenant_id: "t-acme", name: "Acme Traders" })];
    world.members.f1 = [member({ user_id: "u-me", firm_role: "PARTNER", you: true })];
    world.clientLinks.lmf_c = { id: "f1", name: "Rao & Co" };
  });

  it("opens Clients at /app/firm", async () => {
    mount(<RoutePage path="/app/firm" />, "/app/firm");
    expect(await screen.findByRole("table", { name: "Clients" }, FETCHED)).toBeVisible();
  });

  it("opens a client's people at /app/firm/clients/:tenant", async () => {
    mount(<RoutePage path="/app/firm/clients/t-acme" />, "/app/firm/clients/t-acme");
    expect(await screen.findByRole("heading", { name: "Acme Traders" }, FETCHED)).toBeVisible();
  });

  it("opens Team at /app/firm/team", async () => {
    mount(<RoutePage path="/app/firm/team" />, "/app/firm/team");
    expect(await screen.findByRole("table", { name: "Rao & Co team" }, FETCHED)).toBeVisible();
  });

  it("opens the firm inbox at /app/firm/inbox", async () => {
    mount(<RoutePage path="/app/firm/inbox" />, "/app/firm/inbox");
    expect(await screen.findByText("Nothing waiting in any client.", {}, FETCHED)).toBeVisible();
  });

  it("opens the attach page at /app/firm/attach", async () => {
    mount(<RoutePage path="/app/firm/attach" />, "/app/firm/attach?token=lmf_c");
    expect(await screen.findByRole("heading", { name: "Rao & Co" }, FETCHED)).toBeVisible();
  });

  it("opens the join page at /app/firm/join", async () => {
    mount(<RoutePage path="/app/firm/join" />, "/app/firm/join");
    expect(
      await screen.findByText("This link is incomplete. Ask a partner for a new one.", {}, FETCHED),
    ).toBeVisible();
  });
});
