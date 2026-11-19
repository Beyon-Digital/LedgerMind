import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { ApiError, financeV2Api } from "@finops/api-client";

const api = vi.hoisted(() => ({ list: vi.fn() }));

vi.mock("../../lib/finance", async () => {
  const actual = await vi.importActual<typeof import("../../lib/finance")>("../../lib/finance");
  return { ...actual, listAutomations: api.list };
});
vi.mock("../../lib/auth-session", async () => {
  const actual =
    await vi.importActual<typeof import("../../lib/auth-session")>("../../lib/auth-session");
  return { ...actual, sessionUserId: () => "user-me" };
});

import type { AutomationRead } from "../../lib/finance";
import { TRIGGERS, freshName, type TriggerDef } from "../../lib/triggers";
import { TriggersPanel } from "./TriggersPanel";

const TODAY = new Date().toISOString().slice(0, 10);

function row(over: Partial<AutomationRead> & { trigger: string }): AutomationRead {
  const { trigger, ...rest } = over;
  return {
    automation_id: `auto-${trigger}`,
    name: `AI trigger ${trigger}`,
    profile_id: "agent.ap_specialist",
    schedule_kind: trigger === "DAILY_SWEEP" ? "DAILY" : "EVENT",
    approval_mode: "REQUIRED",
    state: "ACTIVE",
    runs_count: 0,
    next_due_at: null,
    action_kind: "AGENT_RUN",
    action: { trigger, daily_cap: 50 },
    max_runs: 10000,
    row_version: 4,
    run_as_user_id: "user-me",
    runs_day: TODAY,
    runs_today: 2,
    ...rest,
  };
}

function receipt(automation: AutomationRead) {
  return { receipt: { state: "SUCCEEDED", result: { automation } }, effects: [] };
}

const post = vi.spyOn(financeV2Api, "commandWithRecovery");

function renderPanel() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={client}>
      <TriggersPanel />
    </QueryClientProvider>,
  );
}

const item = (title: string) => screen.getByText(title).closest("li") as HTMLElement;

beforeEach(() => {
  api.list.mockReset();
  post.mockReset();
});
afterEach(cleanup);

describe("TriggersPanel", () => {
  it("shows the three triggers with their state in words", async () => {
    api.list.mockResolvedValue([
      row({ trigger: "DOCUMENT_REGISTERED" }),
      row({ trigger: "BANK_IMPORT_COMMITTED", state: "SUSPENDED" }),
    ]);
    renderPanel();
    expect(await screen.findByText("Work the AI starts by itself")).toBeVisible();
    await screen.findByText("Documents you upload");
    expect(within(item("Documents you upload")).getByText("On")).toBeVisible();
    expect(within(item("Bank imports")).getByText("Paused")).toBeVisible();
    expect(within(item("Daily review")).getByText("Not set up")).toBeVisible();
    // Every row says what happens to what it proposes: drafts wait for a
    // person, the bank review only suggests, and the daily review only briefs.
    expect(screen.getAllByText("Drafts wait for your approval")).toHaveLength(1);
    expect(
      within(item("Bank imports")).getByText("Suggestions only, nothing is matched or posted"),
    ).toBeVisible();
    expect(
      within(item("Daily review")).getByText("Briefing only, nothing is drafted or posted"),
    ).toBeVisible();
    expect(within(item("Daily review")).getByText(/adds a task to review it/)).toBeVisible();
    expect(screen.getByRole("button", { name: "Pause Documents you upload" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Turn on Bank imports" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Turn on Daily review" })).toBeVisible();
  });

  it("shows who it acts as and today's count against the cap", async () => {
    api.list.mockResolvedValue([
      row({ trigger: "DOCUMENT_REGISTERED", run_as_user_id: "user-me", runs_today: 12 }),
      row({
        trigger: "BANK_IMPORT_COMMITTED",
        run_as_user_id: "user-other",
        runs_today: 7,
        runs_day: "2020-01-01",
        action: { trigger: "BANK_IMPORT_COMMITTED", daily_cap: 20 },
      }),
    ]);
    renderPanel();
    await screen.findByText("Documents you upload");
    const documents = item("Documents you upload");
    expect(within(documents).getByText("Acts as You")).toBeVisible();
    expect(within(documents).getByText("12 of 50 today")).toBeVisible();
    const bank = item("Bank imports");
    expect(within(bank).getByText("Acts as Another team member")).toBeVisible();
    // A counter from an earlier day reads as zero today.
    expect(within(bank).getByText("0 of 20 today")).toBeVisible();
    // A trigger nobody has set up names nobody.
    expect(within(item("Daily review")).queryByText(/Acts as/)).not.toBeInTheDocument();
    expect(within(item("Daily review")).getByText("0 of 1 today")).toBeVisible();
  });

  it("turning on a new trigger registers it then activates it with the row version", async () => {
    const user = userEvent.setup();
    api.list.mockResolvedValue([]);
    const registered = row({
      trigger: "DAILY_SWEEP",
      state: "NEEDS_REVIEW",
      row_version: 1,
      run_as_user_id: null,
    });
    post.mockResolvedValueOnce(receipt(registered) as never).mockResolvedValueOnce(
      receipt({
        ...registered,
        state: "ACTIVE",
        row_version: 2,
        run_as_user_id: "user-me",
      }) as never,
    );
    renderPanel();
    await user.click(await screen.findByRole("button", { name: "Turn on Daily review" }));

    await waitFor(() => expect(post).toHaveBeenCalledTimes(2));
    const [registerCall, activateCall] = post.mock.calls;
    expect(registerCall?.[0]).toBe("agent.automation.register");
    expect(registerCall?.[1]).toMatchObject({
      action_kind: "AGENT_RUN",
      schedule_kind: "DAILY",
      schedule: { hour_utc: 3 },
      action: { trigger: "DAILY_SWEEP", daily_cap: 1 },
      approval_mode: "REQUIRED",
      profile_id: "agent.controller_reviewer",
    });
    // Nobody is named as the worker: the person who activates is who it acts as.
    expect(registerCall?.[1]).not.toHaveProperty("worker_principal_id");
    expect(activateCall?.[0]).toBe("agent.automation.activate");
    expect(activateCall?.[1]).toEqual({ automation_id: "auto-DAILY_SWEEP", expect_version: 1 });
    expect(await screen.findByText("Daily review turned on")).toBeInTheDocument();
  });

  it("turning on a paused trigger only activates it, and pausing sends suspend", async () => {
    const user = userEvent.setup();
    const paused = row({ trigger: "BANK_IMPORT_COMMITTED", state: "SUSPENDED", row_version: 9 });
    const active = row({ trigger: "DOCUMENT_REGISTERED", row_version: 5 });
    api.list.mockResolvedValue([active, paused]);
    post.mockResolvedValue(receipt({ ...paused, state: "ACTIVE", row_version: 10 }) as never);
    renderPanel();

    await user.click(await screen.findByRole("button", { name: "Turn on Bank imports" }));
    await waitFor(() => expect(post).toHaveBeenCalledTimes(1));
    expect(post.mock.calls[0]?.[0]).toBe("agent.automation.activate");
    expect(post.mock.calls[0]?.[1]).toEqual({
      automation_id: "auto-BANK_IMPORT_COMMITTED",
      expect_version: 9,
    });

    post.mockResolvedValue(receipt({ ...active, state: "SUSPENDED", row_version: 6 }) as never);
    await user.click(screen.getByRole("button", { name: "Pause Documents you upload" }));
    await waitFor(() => expect(post).toHaveBeenCalledTimes(2));
    expect(post.mock.calls[1]?.[0]).toBe("agent.automation.suspend");
    expect(post.mock.calls[1]?.[1]).toEqual({
      automation_id: "auto-DOCUMENT_REGISTERED",
      expect_version: 5,
    });
    expect(await screen.findByText("Documents you upload paused")).toBeInTheDocument();
  });

  it("says plainly when the person lacks permission, and changes nothing on screen", async () => {
    const user = userEvent.setup();
    api.list.mockResolvedValue([row({ trigger: "DOCUMENT_REGISTERED", state: "SUSPENDED" })]);
    post.mockRejectedValue(new ApiError(403, "forbidden", "Forbidden", "FORBIDDEN"));
    renderPanel();
    await user.click(await screen.findByRole("button", { name: "Turn on Documents you upload" }));
    expect(await screen.findByText(/You don’t have permission to change this/)).toBeVisible();
    expect(within(item("Documents you upload")).getByText("Paused")).toBeVisible();
    // The button is back for another try.
    expect(screen.getByRole("button", { name: "Turn on Documents you upload" })).toBeEnabled();
  });

  it("reads again and retries once when the row changed under it", async () => {
    const user = userEvent.setup();
    const stale = row({ trigger: "DOCUMENT_REGISTERED", state: "SUSPENDED", row_version: 3 });
    const fresh = { ...stale, row_version: 8 };
    api.list.mockResolvedValueOnce([stale]).mockResolvedValue([fresh]);
    post
      .mockRejectedValueOnce(new ApiError(409, "conflict", "Conflict", "VERSION_CONFLICT"))
      .mockResolvedValueOnce(receipt({ ...fresh, state: "ACTIVE", row_version: 9 }) as never);
    renderPanel();
    await user.click(await screen.findByRole("button", { name: "Turn on Documents you upload" }));

    await waitFor(() => expect(post).toHaveBeenCalledTimes(2));
    expect(post.mock.calls[0]?.[1]).toMatchObject({ expect_version: 3 });
    expect(post.mock.calls[1]?.[1]).toMatchObject({ expect_version: 8 });
    expect(await screen.findByText("Documents you upload turned on")).toBeInTheDocument();
  });

  it("gives up with a plain message when the retry also conflicts", async () => {
    const user = userEvent.setup();
    api.list.mockResolvedValue([row({ trigger: "DOCUMENT_REGISTERED", state: "SUSPENDED" })]);
    post.mockRejectedValue(new ApiError(409, "conflict", "Conflict", "VERSION_CONFLICT"));
    renderPanel();
    await user.click(await screen.findByRole("button", { name: "Turn on Documents you upload" }));
    expect(await screen.findByText(/This changed while you were looking/)).toBeVisible();
    expect(post).toHaveBeenCalledTimes(2);
  });

  it("says a trigger reached its limit and turning it on registers a new one under a fresh name", async () => {
    const user = userEvent.setup();
    const spent = row({
      trigger: "DAILY_SWEEP",
      state: "EXHAUSTED",
      name: "AI trigger: daily review",
    });
    api.list.mockResolvedValue([spent]);
    const registered = row({
      trigger: "DAILY_SWEEP",
      automation_id: "auto-new",
      state: "NEEDS_REVIEW",
      row_version: 1,
      run_as_user_id: null,
    });
    post
      .mockResolvedValueOnce(receipt(registered) as never)
      .mockResolvedValueOnce(receipt({ ...registered, state: "ACTIVE", row_version: 2 }) as never);
    renderPanel();
    await screen.findByText("Daily review");
    const daily = item("Daily review");
    expect(within(daily).getByText("Run limit reached")).toBeVisible();

    await user.click(within(daily).getByRole("button", { name: "Turn on Daily review" }));
    await waitFor(() => expect(post).toHaveBeenCalledTimes(2));
    expect(post.mock.calls[0]?.[0]).toBe("agent.automation.register");
    expect(post.mock.calls[0]?.[1]).toMatchObject({ name: "AI trigger: daily review (2)" });
    expect(post.mock.calls[1]?.[1]).toEqual({ automation_id: "auto-new", expect_version: 1 });
  });

  it("treats a cancelled or disabled trigger as not set up and never revives it", async () => {
    const user = userEvent.setup();
    api.list.mockResolvedValue([
      row({ trigger: "BANK_IMPORT_COMMITTED", state: "DISABLED", automation_id: "auto-off" }),
      row({
        trigger: "DOCUMENT_REGISTERED",
        state: "CANCELLED",
        automation_id: "auto-cancelled",
        name: "AI trigger: documents you upload",
      }),
    ]);
    const registered = row({
      trigger: "BANK_IMPORT_COMMITTED",
      automation_id: "auto-new",
      state: "NEEDS_REVIEW",
      row_version: 1,
    });
    post
      .mockResolvedValueOnce(receipt(registered) as never)
      .mockResolvedValueOnce(receipt({ ...registered, state: "ACTIVE", row_version: 2 }) as never);
    renderPanel();
    await screen.findByText("Bank imports");
    expect(within(item("Bank imports")).getByText("Not set up")).toBeVisible();
    expect(within(item("Documents you upload")).getByText("Not set up")).toBeVisible();

    await user.click(screen.getByRole("button", { name: "Turn on Bank imports" }));
    await waitFor(() => expect(post).toHaveBeenCalledTimes(2));
    // Registered anew; the disabled row is never activated.
    expect(post.mock.calls[0]?.[0]).toBe("agent.automation.register");
    expect(post.mock.calls[1]?.[1]).toEqual({ automation_id: "auto-new", expect_version: 1 });
  });

  it("picks the first name no row uses", () => {
    const def = TRIGGERS[0] as TriggerDef;
    const named = (name: string) => row({ trigger: "DOCUMENT_REGISTERED", name });
    expect(freshName(def, [])).toBe(def.name);
    expect(freshName(def, [named(def.name)])).toBe(`${def.name} (2)`);
    expect(freshName(def, [named(def.name), named(`${def.name} (2)`)])).toBe(`${def.name} (3)`);
  });

  it("shows a loading state, then an error with a retry that reads again", async () => {
    const user = userEvent.setup();
    api.list.mockReturnValue(new Promise(() => undefined));
    renderPanel();
    expect(screen.getByLabelText("Loading triggers")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /turn on|pause/i })).not.toBeInTheDocument();
    cleanup();

    api.list.mockReset();
    api.list.mockRejectedValueOnce(new Error("boom")).mockResolvedValue([]);
    renderPanel();
    expect(await screen.findByText("boom")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByRole("button", { name: "Turn on Daily review" })).toBeVisible();
  });
});
