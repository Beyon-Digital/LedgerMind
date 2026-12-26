import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { formatAmount, resetClientEnvironment } from "@finops/api-client";

import { activeTenantId, clearWorkspace } from "../../lib/active-workspace";
import { FirmInboxPage } from "./FirmInboxPage";
import { emptyWorld, mount, onPhone, serve, waiting, writes, type World } from "./testServer";

let world: World;
const ACME = { tenant_id: "t-acme", name: "Acme Traders" };
const BIRCH = { tenant_id: "t-birch", name: "Birch Foods" };

const show = () => mount(<FirmInboxPage />, "/app/firm/inbox");

beforeEach(() => {
  localStorage.clear();
  world = serve(emptyWorld());
  world.firms = [{ id: "f1", name: "Rao & Co", firm_role: "STAFF", clients: 2 }];
  world.tenants.push(
    { tenant_id: "t-acme", name: "Acme Traders", role: "FINANCE_MANAGER" },
    { tenant_id: "t-birch", name: "Birch Foods", role: "DATA_ENTRY" },
  );
  world.inbox.f1 = [
    waiting({
      key: "approval:1",
      workspace: ACME,
      title: "Approve a bill",
      detail: "Sunrise Stationers",
      amount: "21712.0000",
      currency: "INR",
      open: { href_kind: "bill", id: "b-1" },
    }),
    // The same key in another workspace is another thing.
    waiting({ key: "approval:1", workspace: BIRCH, title: "Approve a journal" }),
  ];
});
afterEach(() => {
  clearWorkspace();
  resetClientEnvironment();
  vi.restoreAllMocks();
});

describe("FirmInboxPage", () => {
  it("lists what waits across clients, each row naming its workspace", async () => {
    show();
    const table = await screen.findByRole("table", { name: "Firm inbox" });
    const rows = within(table).getAllByRole("row").slice(1);
    expect(rows).toHaveLength(2);
    expect(rows[0]).toHaveTextContent("Acme Traders");
    expect(rows[0]).toHaveTextContent("A person must approve it.");
    expect(within(rows[0]!).getByText(formatAmount("21712.0000", "INR"))).toBeVisible();
    expect(rows[1]).toHaveTextContent("Birch Foods");
    // Nothing is decided from here.
    expect(screen.queryByRole("button", { name: /^Approve$/ })).toBeNull();
  });

  it("opens a row's record in its own workspace", async () => {
    const user = userEvent.setup();
    show();
    await user.click(
      await screen.findByRole("button", { name: "Open Approve a bill in Acme Traders" }),
    );
    expect(activeTenantId()).toBe("t-acme");
    expect(window.location.pathname).toBe("/app/money/bills/b-1");
    expect(writes(world)).toEqual([]);
  });

  it("opens the workspace's own Inbox when the thing has no screen", async () => {
    const user = userEvent.setup();
    show();
    await user.click(
      await screen.findByRole("button", { name: "Open Approve a journal in Birch Foods" }),
    );
    expect(activeTenantId()).toBe("t-birch");
    expect(window.location.pathname).toBe("/app/tasks");
  });

  it("adds the next page to the list, and keeps it when a page fails", async () => {
    const user = userEvent.setup();
    world.inbox.f1 = Array.from({ length: 30 }, (_, index) =>
      waiting({ key: `approval:${index}`, workspace: ACME, title: `Bill ${index}` }),
    );
    show();
    await screen.findByText("Bill 24");
    expect(screen.queryByText("Bill 25")).toBeNull();
    world.failures["GET /api/v2/firm/firms/f1/inbox"] = { status: 500 };
    await user.click(screen.getByRole("button", { name: "Show more" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("We couldn’t load more.");
    expect(screen.getByText("Bill 0")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Show more" }));
    expect(await screen.findByText("Bill 29")).toBeVisible();
    await waitFor(() => expect(screen.queryByRole("button", { name: "Show more" })).toBeNull());
  });

  it("folds everything under the client's name on a phone", async () => {
    const restore = onPhone();
    try {
      show();
      const open = await screen.findByRole("button", {
        name: "Open Approve a bill in Acme Traders",
      });
      expect(open.closest("td")).toHaveTextContent("Acme Traders");
      expect(open.closest("td")).toHaveTextContent(formatAmount("21712.0000", "INR"));
      expect(screen.queryByRole("columnheader", { name: "Client" })).toBeNull();
    } finally {
      restore();
    }
  });

  it("offers a retry when it cannot be read", async () => {
    const user = userEvent.setup();
    world.failures["GET /api/v2/firm/firms/f1/inbox"] = { status: 500 };
    show();
    await user.click(await screen.findByRole("button", { name: "Try again" }));
    expect(await screen.findByRole("table", { name: "Firm inbox" })).toBeVisible();
  });
});
