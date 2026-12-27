//! GST return rows in Tasks say which return they are about and open it, and
//! the switch that raises them keeps to what the server accepts.

import { cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { resetClientEnvironment, type NeedItem } from "@finops/api-client";

import { clearWorkspace } from "../../lib/active-workspace";
import { data, done, json, mount, page, serve, type Call } from "../lists/testTransport";
import { TriggersPanel } from "../automations/TriggersPanel";
import { parseDays } from "../automations/ReturnSettingsDialog";
import { gstRegistration } from "../suite/lineTaxFixtures";
import { TasksPage } from "../tasks/TasksPage";
import { indiaToday } from "@finops/api-client";

const NOW = new Date("2026-12-08T20:00:00Z"); // The 9th in India.
beforeEach(() => vi.useFakeTimers({ now: NOW, toFake: ["Date"] }));
afterEach(() => {
  cleanup();
  clearWorkspace();
  resetClientEnvironment();
  vi.useRealTimers();
});

const need = (id: string, title: string): NeedItem => ({
  key: `work_item:${id}`,
  kind: "work_item",
  id,
  title,
  detail: null,
  who: "Raised automatically",
  created_at: "2026-12-08T03:00:00Z",
  expires_at: "2026-12-11T18:29:59Z",
  amount: null,
  currency: null,
  readable: null,
  rule: null,
  waiting_reason: { code: "work_item", words: "A person needs to look at this" },
  decide: { kind: "open_record", href_kind: "work_item", id },
  open: { href_kind: "work_item", id },
  record: null,
});
const item = (id: string, type: string, over: Record<string, unknown> = {}) => ({
  work_item_id: id,
  item_type: `tax.return.${type}`,
  safe_parameters: {
    registration_id: gstRegistration().id,
    form: "GSTR1",
    period: "2026-11",
    period_start: "2026-11",
    period_months: 1,
    due_date: "2026-12-11",
    ...over,
  },
});

describe("GST returns in Tasks", () => {
  const start = (needs: NeedItem[], items: unknown[], registrations = [gstRegistration()]) => {
    const server = serve((call) => {
      if (call.name === "workflow/needs_you")
        return data({ items: needs, next_cursor: null, count: needs.length });
      if (call.name === "workflow/list_work_items") return page(items);
      if (call.name === "tax/registrations") return data({ registrations, can_configure: true });
      return undefined;
    });
    mount(<TasksPage />);
    return server;
  };

  it("names a return that is ready, due or overdue, and opens it", async () => {
    start(
      [need("w1", "Ready"), need("w2", "Due"), need("w3", "Overdue")],
      [
        item("w1", "ready", { form: "GSTR3B", blocking: 2, warnings: 1, due_date: "2026-12-20" }),
        item("w2", "due"),
        item("w3", "overdue", { period_start: "2026-10", due_date: "2026-11-11" }),
      ],
    );
    expect(await screen.findByText("GSTR-3B for Nov 2026 is ready to check")).toBeVisible();
    expect(screen.getByText("3 need attention · Return is due in 11 days")).toBeVisible();
    expect(screen.getByText("GSTR-1 for Nov 2026 is due in 2 days")).toBeVisible();
    expect(screen.getByText("GSTR-1 for Oct 2026 is overdue")).toBeVisible();
    expect(screen.queryByText("A person needs to look at this")).toBeNull();
    const links = screen.getAllByRole("link", { name: "Review" });
    expect(links.map((link) => link.getAttribute("href"))).toContain(
      `/app/tools/tax/returns/${gstRegistration().id}/gstr1/2026-11`,
    );
  });

  it("says which GSTIN only when there are several", async () => {
    const other = { ...gstRegistration(), id: "reg-2", registration_number: "29X" };
    start([need("w2", "Due")], [item("w2", "due")], [gstRegistration(), other]);
    expect(await screen.findByText(gstRegistration().registration_number)).toBeVisible();
  });

  it("reads nothing more when no row is about a return, and leaves an unknown one", async () => {
    const quiet = start([need("w1", "Dead letter")], []);
    expect(await screen.findByText("Dead letter")).toBeVisible();
    expect(quiet.reads("workflow/list_work_items")).toHaveLength(0);
    cleanup();
    start([need("w1", "Due")], [item("w1", "due", { period_start: "nonsense" })]);
    expect(await screen.findByText("Due")).toBeVisible();
  });

  it("counts the days in India", () => {
    expect(indiaToday(new Date("2026-12-08T18:29:00Z"))).toBe("2026-12-08");
    expect(indiaToday(new Date("2026-12-08T18:30:00Z"))).toBe("2026-12-09");
  });
});

describe("the switch for GST returns", () => {
  let rows: Array<Record<string, unknown>>;
  let country: string;
  let refuse: string | null;
  const row = (over: Record<string, unknown> = {}) => ({
    automation_id: "auto-1",
    name: "AI trigger: GST returns",
    state: "ACTIVE",
    action_kind: "AGENT_RUN",
    action: { trigger: "TAX_RETURN_PREP", daily_cap: 5, reminder_days: [7, 3, 1] },
    row_version: 4,
    runs_day: null,
    runs_today: 0,
    run_as_user_id: null,
    ...over,
  });
  beforeEach(() => {
    rows = [];
    country = "IN";
    refuse = null;
  });
  const start = () => {
    const server = serve((call: Call) => {
      if (call.url.pathname === "/api/v1/preferences")
        return json({ base_currency: "INR", country });
      if (call.name === "tax/registrations")
        return data({ registrations: [gstRegistration()], can_configure: true });
      if (call.name === "copilot/list_automations") return page(rows);
      if (call.name === refuse) return json({ error: { code: "DEPENDENCY", message: "no" } }, 503);
      if (call.name === "agent.automation.register") {
        const made = row({
          ...call.body!.payload,
          automation_id: `auto-${rows.length + 1}`,
          state: "NEEDS_REVIEW",
          row_version: 1,
        });
        rows = [made, ...rows];
        return done({ automation: made });
      }
      const to = { activate: "ACTIVE", suspend: "SUSPENDED", cancel: "CANCELLED" }[
        call.name.replace("agent.automation.", "") as "activate"
      ];
      if (!to) return undefined;
      const one = rows.find((r) => r.automation_id === call.body!.payload!.automation_id)!;
      one.state = to;
      return done({ automation: one });
    });
    mount(<TriggersPanel />);
    return server;
  };
  const user = () => userEvent.setup();
  const names = (server: ReturnType<typeof start>) => server.commands().map((c) => c.name);

  it("is offered only where there is a GST registration", async () => {
    country = "US";
    start();
    expect(await screen.findByText("Daily review")).toBeVisible();
    expect(screen.queryByText("GST returns")).toBeNull();
  });

  it("asks for the most in a day and the reminder days, then turns on", async () => {
    const server = start();
    const me = user();
    await me.click(await screen.findByRole("button", { name: "Turn on GST returns" }));
    const dialog = await screen.findByRole("dialog", { name: "GST returns" });
    const cap = within(dialog).getByLabelText(/Most returns prepared in a day/);
    const days = within(dialog).getByLabelText(/Days before the due date/);
    expect(days).toHaveValue("7, 3, 1");
    await me.clear(cap);
    await me.type(cap, "11");
    await me.clear(days);
    await me.type(days, "20");
    await me.click(within(dialog).getByRole("button", { name: "Turn on" }));
    expect(within(dialog).getByText("Enter 1 to 10.")).toBeVisible();
    expect(within(dialog).getByText("Enter up to 4 days, each from 1 to 15.")).toBeVisible();
    expect(server.commands()).toHaveLength(0);
    await me.clear(cap);
    await me.type(cap, "3");
    await me.clear(days);
    await me.type(days, "2 10");
    await me.click(within(dialog).getByRole("button", { name: "Turn on" }));
    expect(await screen.findByText("GST returns turned on")).toBeInTheDocument();
    expect(names(server)).toEqual(["agent.automation.register", "agent.automation.activate"]);
    expect(server.commands()[0]!.body!.payload).toMatchObject({
      profile_id: "agent.tax_preparer",
      schedule_kind: "DAILY",
      action: { trigger: "TAX_RETURN_PREP", daily_cap: 3, reminder_days: [10, 2] },
    });
  });

  it("changes settings by replacing the row, and does nothing when none changed", async () => {
    rows = [row()];
    const server = start();
    const me = user();
    await me.click(await screen.findByRole("button", { name: "Settings for GST returns" }));
    await me.click(await screen.findByRole("button", { name: "Save" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(server.commands()).toHaveLength(0);

    await me.click(screen.getByRole("button", { name: "Settings for GST returns" }));
    await me.clear(await screen.findByLabelText(/Days before the due date/));
    await me.click(screen.getByRole("button", { name: "Save" }));
    expect(await screen.findByText("GST returns settings saved")).toBeInTheDocument();
    expect(names(server)).toEqual([
      "agent.automation.cancel",
      "agent.automation.register",
      "agent.automation.activate",
    ]);
    expect(server.commands()[1]!.body!.payload).toMatchObject({
      name: "AI trigger: GST returns (2)",
      action: { reminder_days: [] },
    });
  });

  it("says it is off when the new settings could not be saved", async () => {
    rows = [row()];
    refuse = "agent.automation.register";
    start();
    const me = user();
    await me.click(await screen.findByRole("button", { name: "Settings for GST returns" }));
    await me.clear(await screen.findByLabelText(/Days before the due date/));
    await me.click(screen.getByRole("button", { name: "Save" }));
    expect(await screen.findByText(/weren’t saved, and this is now off/)).toBeVisible();
    expect(await screen.findByRole("button", { name: "Turn on GST returns" })).toBeVisible();
  });

  it("reads days however they are separated", () => {
    expect(parseDays("1,3 , 7 3")).toEqual([7, 3, 1]);
    expect(parseDays(" ")).toEqual([]);
    for (const wrong of ["0", "16", "1.5", "a", "1 2 3 4 5"]) expect(parseDays(wrong)).toBeNull();
  });
});
