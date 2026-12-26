import { act, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { formatAmount, resetClientEnvironment, type Firm } from "@finops/api-client";
import { toast } from "@finops/ui/primitives";

import { activeTenantId, clearWorkspace } from "../../lib/active-workspace";
import { formatDate } from "../../lib/dates";
import { pinnedWorkspaces } from "../../lib/workspace-order";
import { ClientsPage } from "./ClientsPage";
import {
  client,
  emptyWorld,
  link,
  member,
  mount,
  onPhone,
  serve,
  summary,
  writes,
  type World,
} from "./testServer";

const firm = (role: Firm["firm_role"], over: Partial<Firm> = {}): Firm => ({
  id: "f1",
  name: "Rao & Co",
  firm_role: role,
  clients: 3,
  ...over,
});

let world: World;

/** Three clients: one that needs a person, one overdue, one up to date. */
function withClients(role: Firm["firm_role"] = "PARTNER"): World {
  world.firms = [firm(role)];
  world.clients.f1 = [
    client({
      tenant_id: "t-acme",
      name: "Acme Traders",
      your_role: "FINANCE_MANAGER",
      people: 2,
      summary: summary({
        needs_you: 4,
        bank_lines_to_review: 12,
        receivables_overdue_count: 3,
        receivables_overdue_total: "120000.5000",
        close_state: "2026-11-30",
      }),
    }),
    client({
      tenant_id: "t-birch",
      name: "Birch Foods",
      people: 1,
      summary: summary({
        payables_overdue_count: 1,
        payables_overdue_total: "950.0000",
        currency: "USD",
        close_state: "OPEN",
      }),
    }),
    client({ tenant_id: "t-cedar", name: "Cedar Labs", people: 0, summary: summary() }),
    client({ tenant_id: "t-dune", name: "Dune Logistics", people: 0 }),
  ];
  return world;
}

const rowOf = (name: string): HTMLElement =>
  screen.getByRole("button", { name }).closest("tr") as HTMLElement;

const namesInOrder = (): string[] =>
  within(screen.getByRole("table", { name: "Clients" }))
    .getAllByRole("row")
    .slice(1)
    .map((row) => within(row).getAllByRole("button")[1]?.textContent ?? "");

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

describe("ClientsPage: what a client's summary says", () => {
  it("shows a total for each currency, never one for all", async () => {
    withClients();
    const [acme] = world.clients.f1!;
    acme!.summary = summary({
      receivables_overdue_count: 3,
      receivables_overdue_total: "120000.5000",
      close_state: "CLOSED_TO:2026-11-30",
      by_currency: [
        {
          currency: "INR",
          receivables_overdue_count: 2,
          receivables_overdue_total: "120000.5000",
          payables_overdue_count: 0,
          payables_overdue_total: "0.0000",
        },
        {
          currency: "USD",
          receivables_overdue_count: 1,
          receivables_overdue_total: "950.0000",
          payables_overdue_count: 0,
          payables_overdue_total: "0.0000",
        },
      ],
    });
    mount(<ClientsPage />);
    await screen.findByRole("button", { name: "Acme Traders" });
    const row = within(rowOf("Acme Traders"));
    expect(row.getByText(formatAmount("120000.5000", "INR"))).toBeVisible();
    expect(row.getByText(formatAmount("950.0000", "USD"))).toBeVisible();
    expect(row.getByText("3 invoices")).toBeVisible();
    // Nothing payable is overdue in either currency.
    expect(row.queryByText(/bill/)).toBeNull();
    expect(row.getByText("Closed to Nov 30, 2026")).toBeVisible();
  });
});

describe("ClientsPage: someone in no firm", () => {
  it("offers one action, which creates a firm from its name", async () => {
    const user = userEvent.setup();
    mount(<ClientsPage />);
    expect(await screen.findByText("You are not in a firm yet.")).toBeVisible();
    expect(screen.queryByRole("table")).toBeNull();

    await user.click(screen.getByRole("button", { name: "Create a firm" }));
    const dialog = screen.getByRole("dialog", { name: "Create a firm" });
    await user.type(within(dialog).getByLabelText("Name"), "  Rao & Co ");
    await user.click(within(dialog).getByRole("button", { name: "Create" }));

    expect(await screen.findByText("No clients yet.")).toBeVisible();
    expect(writes(world)).toEqual([
      { method: "POST", path: "/api/v2/firm/firms", body: { name: "Rao & Co" } },
    ]);
  });

  it("says why a name was refused", async () => {
    const user = userEvent.setup();
    world.failures["POST /api/v2/firm/firms"] = {
      status: 400,
      message: "name must be 1 to 120 characters",
    };
    mount(<ClientsPage />);
    await user.click(await screen.findByRole("button", { name: "Create a firm" }));
    await user.type(screen.getByLabelText("Name"), "x");
    await user.click(screen.getByRole("button", { name: "Create" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Name must be 1 to 120 characters.");
  });
});

describe("ClientsPage: the list", () => {
  it("shows each client's role, people and summary figures in words and exact money", async () => {
    withClients();
    mount(<ClientsPage />);
    const acme = within(await waitFor(() => rowOf("Acme Traders")));
    expect(acme.getByText("Finance manager")).toBeVisible();
    expect(acme.getByText("Needs you")).toBeVisible();
    expect(acme.getByText("Overdue")).toBeVisible();
    expect(acme.getByRole("button", { name: "2 people on Acme Traders" })).toBeVisible();
    expect(acme.getByText("4")).toBeVisible();
    expect(acme.getByText("12")).toBeVisible();
    // Exact money through the app's formatter: no rounding of the four decimals.
    expect(formatAmount("120000.5000", "INR")).toBe("₹1,20,000.50");
    expect(acme.getByText("₹1,20,000.50")).toBeVisible();
    expect(acme.getByText("3 invoices")).toBeVisible();
    expect(
      acme.getByText(`Closed to ${formatDate("2026-11-30", { dateStyle: "medium" })}`),
    ).toBeVisible();
    expect(
      acme.getByText(
        `As of ${formatDate("2026-12-25T06:30:00Z", {
          month: "short",
          day: "numeric",
          hour: "numeric",
          minute: "2-digit",
        })}`,
      ),
    ).toBeVisible();

    const birch = within(rowOf("Birch Foods"));
    expect(birch.getByText("$950.00")).toBeVisible();
    expect(birch.getByText("1 bill")).toBeVisible();
    expect(birch.getByText("Open")).toBeVisible();
    // No role there: nothing is said about one.
    expect(birch.queryByText(/manager|entry|auditor|accountant/i)).toBeNull();

    expect(within(rowOf("Cedar Labs")).getByText("Up to date")).toBeVisible();
  });

  it("holds a quiet place for a client whose summary has not been read", async () => {
    withClients();
    mount(<ClientsPage />);
    const dune = within(await waitFor(() => rowOf("Dune Logistics")));
    expect(dune.getByText("No summary yet")).toBeVisible();
    expect(dune.queryByText("Up to date")).toBeNull();
  });

  it("searches by any word of the name", async () => {
    const user = userEvent.setup();
    withClients();
    mount(<ClientsPage />);
    await screen.findByRole("button", { name: "Acme Traders" });
    await user.type(screen.getByRole("searchbox", { name: "Search clients" }), "foods bir");
    expect(namesInOrder()).toEqual(["Birch Foods"]);
    await user.clear(screen.getByRole("searchbox", { name: "Search clients" }));
    await user.type(screen.getByRole("searchbox", { name: "Search clients" }), "zzz");
    expect(screen.getByText("No matches.")).toBeVisible();
  });

  it("filters by status, with a count on each filter", async () => {
    const user = userEvent.setup();
    withClients();
    mount(<ClientsPage />);
    await screen.findByRole("button", { name: "Acme Traders" });
    const filters = screen.getByRole("tablist", { name: "Status" });
    expect(within(filters).getByRole("tab", { name: "All · 4" })).toHaveAttribute(
      "aria-selected",
      "true",
    );
    await user.click(within(filters).getByRole("tab", { name: "Needs you · 1" }));
    expect(namesInOrder()).toEqual(["Acme Traders"]);
    // Acme needs a person and is overdue: it is counted under both.
    await user.click(within(filters).getByRole("tab", { name: "Overdue · 2" }));
    expect(namesInOrder()).toEqual(["Acme Traders", "Birch Foods"]);
    await user.click(within(filters).getByRole("tab", { name: "Up to date · 1" }));
    expect(namesInOrder()).toEqual(["Cedar Labs"]);
  });

  it("sorts by name or by what needs a person, and says which", async () => {
    const user = userEvent.setup();
    withClients();
    world.clients.f1![2]!.summary = summary({ needs_you: 9 });
    mount(<ClientsPage />);
    await screen.findByRole("button", { name: "Acme Traders" });
    const nameHead = screen.getByRole("columnheader", { name: "Client" });
    const needsHead = screen.getByRole("columnheader", { name: "Needs you" });
    expect(nameHead).toHaveAttribute("aria-sort", "ascending");
    expect(namesInOrder()).toEqual(["Acme Traders", "Birch Foods", "Cedar Labs", "Dune Logistics"]);

    await user.click(within(nameHead).getByRole("button"));
    expect(nameHead).toHaveAttribute("aria-sort", "descending");
    expect(namesInOrder()).toEqual(["Dune Logistics", "Cedar Labs", "Birch Foods", "Acme Traders"]);

    // Most waiting first; a client with no summary goes last.
    await user.click(within(needsHead).getByRole("button"));
    expect(needsHead).toHaveAttribute("aria-sort", "descending");
    expect(nameHead).toHaveAttribute("aria-sort", "none");
    expect(namesInOrder()).toEqual(["Cedar Labs", "Acme Traders", "Birch Foods", "Dune Logistics"]);
  });

  it("pins a client to the top and remembers it on this device", async () => {
    const user = userEvent.setup();
    withClients();
    mount(<ClientsPage />);
    await screen.findByRole("button", { name: "Acme Traders" });
    const pin = screen.getByRole("button", { name: "Pin Cedar Labs" });
    expect(pin).toHaveAttribute("aria-pressed", "false");
    await user.click(pin);
    expect(namesInOrder()[0]).toBe("Cedar Labs");
    expect(screen.getByRole("button", { name: "Unpin Cedar Labs" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    expect(pinnedWorkspaces()).toEqual(["t-cedar"]);
    await user.click(screen.getByRole("button", { name: "Unpin Cedar Labs" }));
    expect(namesInOrder()[0]).toBe("Acme Traders");
  });

  it("opens a client the caller has a role in as the active workspace, on Home", async () => {
    const user = userEvent.setup();
    withClients();
    mount(<ClientsPage />);
    await user.click(await screen.findByRole("button", { name: "Acme Traders" }));
    expect(activeTenantId()).toBe("t-acme");
    expect(window.location.pathname).toBe("/app/home");
  });

  it("opens the people of a client the caller is not assigned to", async () => {
    const user = userEvent.setup();
    withClients();
    mount(<ClientsPage />);
    await user.click(await screen.findByRole("button", { name: "Birch Foods" }));
    expect(activeTenantId()).not.toBe("t-birch");
    expect(window.location.pathname).toBe("/app/firm/clients/t-birch");
  });

  it("is operable from the keyboard: sort, open and the people of a client", async () => {
    const user = userEvent.setup();
    withClients();
    mount(<ClientsPage />);
    await screen.findByRole("button", { name: "Acme Traders" });
    within(screen.getByRole("columnheader", { name: "Client" }))
      .getByRole("button")
      .focus();
    await user.keyboard("{Enter}");
    expect(namesInOrder()[0]).toBe("Dune Logistics");
    screen.getByRole("button", { name: "1 person on Birch Foods" }).focus();
    await user.keyboard(" ");
    expect(window.location.pathname).toBe("/app/firm/clients/t-birch");
  });

  it("says so when the clients cannot be read, and tries again", async () => {
    const user = userEvent.setup();
    withClients();
    world.failures["GET /api/v2/firm/firms/f1/clients"] = { status: 500 };
    mount(<ClientsPage />);
    expect(await screen.findByRole("alert")).toHaveTextContent("We couldn’t load the clients.");
    await user.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByRole("button", { name: "Acme Traders" })).toBeVisible();
  });
});

describe("ClientsPage: what each firm role can do", () => {
  it("gives a partner Add client and Team, each an action named in the header", async () => {
    const user = userEvent.setup();
    withClients("PARTNER");
    mount(<ClientsPage />);
    await screen.findByRole("button", { name: "Acme Traders" });
    // The name is also what shows on hover.
    expect(screen.getByRole("button", { name: "Add client" })).toHaveAttribute(
      "title",
      "Add client",
    );
    const team = screen.getByRole("link", { name: "Team" });
    expect(team).toHaveAttribute("title", "Team");
    await user.click(team);
    expect(window.location.pathname).toBe("/app/firm/team");
  });

  it("gives a manager Add client but not Team", async () => {
    withClients("MANAGER");
    mount(<ClientsPage />);
    await screen.findByRole("button", { name: "Acme Traders" });
    expect(screen.getByRole("button", { name: "Add client" })).toBeVisible();
    expect(screen.queryByRole("link", { name: "Team" })).toBeNull();
  });

  it("gives staff neither, and no way into a client's people", async () => {
    withClients("STAFF");
    world.clients.f1 = world.clients.f1!.slice(0, 1);
    mount(<ClientsPage />);
    const acme = within(await waitFor(() => rowOf("Acme Traders")));
    expect(screen.queryByRole("button", { name: "Add client" })).toBeNull();
    expect(screen.queryByRole("link", { name: "Team" })).toBeNull();
    expect(acme.queryByRole("button", { name: /people on/ })).toBeNull();
    expect(acme.getByText("2")).toBeVisible();
  });

  it("tells staff with no clients that none are assigned, with nothing to press", async () => {
    world.firms = [firm("STAFF", { clients: 5 })];
    mount(<ClientsPage />);
    expect(await screen.findByText("No clients are assigned to you.")).toBeVisible();
    expect(screen.queryByRole("button", { name: "Add client" })).toBeNull();
  });

  it("lets a person in several firms switch firm; one firm shows no switch", async () => {
    const user = userEvent.setup();
    withClients();
    world.firms.push({ id: "f2", name: "Northside LLP", firm_role: "STAFF", clients: 1 });
    world.clients.f2 = [
      client({ tenant_id: "t-zen", name: "Zen Studio", your_role: "DATA_ENTRY" }),
    ];
    mount(<ClientsPage />);
    await screen.findByRole("button", { name: "Acme Traders" });
    await user.click(screen.getByRole("button", { name: "Firm: Rao & Co" }));
    await user.click(screen.getByRole("menuitem", { name: "Northside LLP" }));
    expect(await screen.findByRole("button", { name: "Zen Studio" })).toBeVisible();
    expect(screen.queryByRole("button", { name: "Acme Traders" })).toBeNull();
    // Staff there: the partner's actions are gone.
    expect(screen.queryByRole("button", { name: "Add client" })).toBeNull();
    // Remembered on this device, and forgotten when the person signs out.
    expect(localStorage.getItem("ledgermind.firm.active")).toBe("f2");
    act(() => clearWorkspace());
    expect(localStorage.getItem("ledgermind.firm.active")).toBeNull();
  });

  it("shows no firm switch to someone in one firm", async () => {
    withClients();
    mount(<ClientsPage />);
    await screen.findByRole("button", { name: "Acme Traders" });
    expect(screen.queryByRole("button", { name: /^Firm:/ })).toBeNull();
  });
});

describe("ClientsPage: adding a client", () => {
  beforeEach(() => {
    withClients("MANAGER");
    world.members.f1 = [member({ user_id: "u-me", firm_role: "MANAGER", you: true })];
    world.tenants = [
      { tenant_id: "tenant-open", name: "Open books", role: "COMPANY_OWNER" },
      { tenant_id: "t-new", name: "New Client Pvt", role: "COMPANY_OWNER" },
      // Already a client, held through the firm, and not the caller's to attach.
      {
        tenant_id: "t-acme",
        name: "Acme Traders",
        role: "FINANCE_MANAGER",
        firm: { id: "f1", name: "Rao & Co" },
      },
      { tenant_id: "t-other", name: "Someone else's", role: "DATA_ENTRY" },
    ];
  });

  it("makes a client link, shows it once and copies it", async () => {
    const user = userEvent.setup();
    const copied = vi.spyOn(navigator.clipboard, "writeText").mockResolvedValue();
    mount(<ClientsPage />);
    await user.click(await screen.findByRole("button", { name: "Add client" }));
    const dialog = within(screen.getByRole("dialog", { name: "Add client" }));
    await user.click(dialog.getByRole("button", { name: "Create link" }));

    const link = await dialog.findByLabelText("Client link");
    const url = `${window.location.origin}/app/firm/attach?token=lmf_client_once`;
    expect(link).toHaveValue(url);
    expect(writes(world)).toEqual([
      {
        method: "POST",
        path: "/api/v2/firm/firms/f1/links",
        body: { kind: "CLIENT", ttl_hours: 72 },
      },
    ]);
    await user.click(dialog.getByRole("button", { name: "Copy link" }));
    expect(copied).toHaveBeenCalledWith(url);
    expect(dialog.getByRole("status")).toHaveTextContent("Copied");

    // Closing forgets the token: a reopened dialog starts over.
    await user.click(dialog.getByRole("button", { name: "Done" }));
    await user.click(screen.getByRole("button", { name: "Add client" }));
    expect(screen.queryByLabelText("Client link")).toBeNull();
    expect(JSON.stringify(localStorage)).not.toContain("lmf_client_once");
  });

  it("lists the client links still open beside the form, a new one included", async () => {
    const user = userEvent.setup();
    world.links.f1 = [link({ id: "l9", kind: "CLIENT", note: "Birch Foods" })];
    mount(<ClientsPage />);
    await user.click(await screen.findByRole("button", { name: "Add client" }));
    const dialog = within(screen.getByRole("dialog", { name: "Add client" }));
    expect(await dialog.findByText("Birch Foods")).toBeVisible();
    await user.type(dialog.getByLabelText("Client"), "Cedar Labs");
    await user.click(dialog.getByRole("button", { name: "Create link" }));
    expect(await dialog.findByText("Cedar Labs")).toBeVisible();
    await user.click(dialog.getByRole("button", { name: "Withdraw Birch Foods" }));
    await waitFor(() => expect(dialog.queryByText("Birch Foods")).toBeNull());
    expect(writes(world).map(({ method, body }) => [method, body])).toEqual([
      ["POST", { kind: "CLIENT", ttl_hours: 72, note: "Cedar Labs" }],
      ["DELETE", null],
    ]);
  });

  it("attaches a workspace the caller owns, offering only those", async () => {
    const user = userEvent.setup();
    mount(<ClientsPage />);
    await user.click(await screen.findByRole("button", { name: "Add client" }));
    const dialog = within(screen.getByRole("dialog", { name: "Add client" }));
    await user.click(dialog.getByRole("tab", { name: "Your workspace" }));
    await user.click(dialog.getByRole("combobox", { name: "Workspace" }));
    const options = screen.getAllByRole("option").map((option) => option.textContent);
    expect(options).toEqual(["New Client Pvt", "Open books"]);
    await user.click(screen.getByRole("option", { name: "New Client Pvt" }));
    await user.click(dialog.getByRole("button", { name: "Attach" }));

    // The next thing is usually the client's old books.
    expect(await dialog.findByRole("status")).toHaveTextContent("New Client Pvt is a client now.");
    expect(dialog.getByRole("button", { name: "Import their books" })).toBeVisible();
    await user.click(dialog.getByRole("button", { name: "Done" }));
    expect(await screen.findByRole("button", { name: "New Client Pvt" })).toBeVisible();
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(writes(world)).toEqual([
      { method: "POST", path: "/api/v2/firm/firms/f1/clients", body: { tenant_id: "t-new" } },
    ]);
  });

  it("says when the firm is already attached, or the workspace is not the caller's", async () => {
    const user = userEvent.setup();
    world.failures["POST /api/v2/firm/firms/f1/clients"] = {
      status: 409,
      message: "this firm is already attached to the workspace",
    };
    mount(<ClientsPage />);
    await user.click(await screen.findByRole("button", { name: "Add client" }));
    const dialog = within(screen.getByRole("dialog", { name: "Add client" }));
    await user.click(dialog.getByRole("tab", { name: "Your workspace" }));
    await user.click(dialog.getByRole("combobox", { name: "Workspace" }));
    await user.click(screen.getByRole("option", { name: "New Client Pvt" }));
    await user.click(dialog.getByRole("button", { name: "Attach" }));
    expect(await dialog.findByRole("alert")).toHaveTextContent(
      "This firm is already attached to that workspace.",
    );

    world.failures["POST /api/v2/firm/firms/f1/clients"] = { status: 403 };
    await user.click(dialog.getByRole("button", { name: "Attach" }));
    await waitFor(() =>
      expect(dialog.getByRole("alert")).toHaveTextContent(
        "Only the owner of that workspace can attach a firm to it.",
      ),
    );
  });

  it("opens and closes from the keyboard, returning focus to the action", async () => {
    const user = userEvent.setup();
    mount(<ClientsPage />);
    const add = await screen.findByRole("button", { name: "Add client" });
    add.focus();
    await user.keyboard("{Enter}");
    expect(screen.getByRole("dialog", { name: "Add client" })).toBeVisible();
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(add).toHaveFocus();
  });
});

describe("ClientsPage on a phone", () => {
  it("puts each client's status under its name, in a table without a Status column", async () => {
    const restore = onPhone();
    try {
      withClients();
      mount(<ClientsPage />);
      const cell = (await screen.findByRole("button", { name: "Acme Traders" })).closest("td");
      expect(within(cell as HTMLElement).getByText("Needs you")).toBeVisible();
      expect(within(cell as HTMLElement).getByText("Overdue")).toBeVisible();
      expect(screen.queryByRole("columnheader", { name: "Status" })).toBeNull();
      expect(
        within(rowOf("Dune Logistics")).getByText("No summary yet").closest("td"),
      ).toHaveTextContent("Dune Logistics");
    } finally {
      restore();
    }
  });
});
