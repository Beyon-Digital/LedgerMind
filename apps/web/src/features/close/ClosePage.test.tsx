import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { configureClientEnvironment, resetClientEnvironment } from "@finops/api-client";

import { clearWorkspace, resolveActiveWorkspace } from "../../lib/active-workspace";
import { ClosePage } from "./ClosePage";

const TENANT = "close-tenant";
const BOOK = "book-1";

const json = (data: unknown, status = 200) =>
  new Response(JSON.stringify(data), { status, headers: { "content-type": "application/json" } });

type Period = {
  id: string;
  fiscal_year_id: string;
  year_code: string;
  book_id: string;
  seq: number;
  name: string;
  start_date: string;
  end_date: string;
  state: string;
  version: number;
  created_at: string;
};

function period(
  over: Partial<Period> & { name: string; start_date: string; end_date: string },
): Period {
  return {
    id: `period-${over.name}`,
    fiscal_year_id: "fy-2026",
    year_code: "FY2026",
    book_id: BOOK,
    seq: 1,
    state: "CLOSED",
    version: 7,
    created_at: "2026-01-01T00:00:00Z",
    ...over,
  };
}

const CLOSED_NOV = period({ name: "2026-11", start_date: "2026-11-01", end_date: "2026-12-01" });
const CLOSED_DEC = period({ name: "2026-12", start_date: "2026-12-01", end_date: "2027-01-01" });

const ACTIVE_DEFINITION = {
  definition_id: "def-1",
  entity_id: "entity-1",
  book_id: BOOK,
  code: "month-end",
  name: "Month-end close",
  version: 1,
  status: "ACTIVE",
};

interface World {
  definitions: unknown[];
  periods: Period[];
  capabilities: string[];
  approval: { state: string; expires_at: string | null };
  /** Command handlers by operation; the return value is the receipt. */
  commands: Record<string, (payload: Record<string, unknown>) => Record<string, unknown>>;
  calls: { operation: string; payload: Record<string, unknown> }[];
}

let world: World;
let client: QueryClient;

const succeededReceipt = (result: unknown = {}) => ({ state: "SUCCEEDED", result });
const denied = (reason: string, code = "FORBIDDEN") => ({
  state: "DENIED",
  error_code: code,
  error_reason: reason,
});

function future(hours: number): string {
  return new Date(Date.now() + hours * 3_600_000).toISOString();
}

beforeEach(() => {
  clearWorkspace();
  resolveActiveWorkspace({
    tenant_mappings: [{ tenant_id: TENANT }],
    active_tenant_context: TENANT,
  });
  world = {
    definitions: [ACTIVE_DEFINITION],
    periods: [CLOSED_NOV, CLOSED_DEC],
    capabilities: ["period:reopen", "period:close"],
    approval: { state: "REQUESTED", expires_at: future(24) },
    commands: {},
    calls: [],
  };
  configureClientEnvironment({
    apiBaseUrl: "http://finance.test",
    getAccessToken: () => "test",
    getTenantId: () => TENANT,
    fetchImpl: vi.fn(async (input, init = {}) => {
      const path = new URL(String(input)).pathname;
      if (path.endsWith("/context/active_primary_book")) return json({ ok: true, data: BOOK });
      if (path.endsWith("/close/list_definitions"))
        return json({ ok: true, data: { items: world.definitions, next_cursor: null } });
      if (path.endsWith("/close/list_checks"))
        return json({
          ok: true,
          data: {
            items: [
              {
                check_key: "suspense-review",
                ordinal: 1,
                kind: "SUSPENSE_REVIEW",
                level: "HARD",
                evidence_required: false,
                waivable: false,
              },
            ],
            next_cursor: null,
          },
        });
      if (path.endsWith("/core/fiscal_periods"))
        return json({ ok: true, data: { items: world.periods } });
      if (path.endsWith("/api/v2/finance/capabilities"))
        return json({ scope: { membership_id: "m-1", granted_capabilities: world.capabilities } });
      if (path.endsWith("/close/get_run"))
        return json({
          ok: true,
          data: { run_id: "run-1", fiscal_period_id: CLOSED_NOV.id, row_version: 1 },
        });
      if (path.endsWith("/workflow/get_approval")) return json({ ok: true, data: world.approval });
      const command = path.match(/\/commands\/([^/]+)$/);
      if (command) {
        const operation = command[1]!;
        const payload = (JSON.parse(String(init.body)) as { payload: Record<string, unknown> })
          .payload;
        world.calls.push({ operation, payload });
        const handler = world.commands[operation];
        const receipt = handler
          ? handler(payload)
          : { state: "FAILED", error_code: "NOT_AVAILABLE", error_reason: "not_available" };
        return json({ receipt, effects: [] });
      }
      throw new Error(`Unexpected transport call: ${path}`);
    }),
  });
  client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
});

afterEach(() => {
  cleanup();
  client.clear();
  clearWorkspace();
  resetClientEnvironment();
  vi.restoreAllMocks();
});

function renderPage() {
  return render(
    <QueryClientProvider client={client}>
      <ClosePage />
    </QueryClientProvider>,
  );
}

const callsTo = (operation: string) => world.calls.filter((c) => c.operation === operation);

// ---------------------------------------------------------------------------
// Existing close journey
// ---------------------------------------------------------------------------

it("still runs the checks and closes an open period, then offers the reopen", async () => {
  const user = userEvent.setup();
  world.periods = [{ ...CLOSED_NOV, state: "OPEN" }];
  world.commands["close.run.open"] = () =>
    succeededReceipt({ run: { run_id: "run-1", fiscal_period_id: CLOSED_NOV.id, row_version: 1 } });
  world.commands["close.readiness.evaluate"] = () =>
    succeededReceipt({
      run_id: "run-1",
      results: [
        {
          check_key: "suspense-review",
          kind: "SUSPENSE_REVIEW",
          level: "HARD",
          verdict: "PASS",
        },
      ],
      hard_blockers: [],
    });
  world.commands["close.period.commit"] = (payload) => {
    if (payload.to_state === "CLOSED") world.periods = [{ ...CLOSED_NOV, state: "CLOSED" }];
    return succeededReceipt({ to_state: payload.to_state });
  };
  renderPage();

  await user.click(await screen.findByRole("button", { name: "Review and close" }));
  await user.click(await screen.findByRole("button", { name: "Close 2026-11" }));

  expect(await screen.findByText("2026-11 is closed")).toBeInTheDocument();
  await waitFor(() => expect(callsTo("close.period.commit")).toHaveLength(2));
  // The committed period stays the one shown, and it can be reopened.
  expect(await screen.findByRole("button", { name: "Reopen period" })).toBeInTheDocument();
});

it("lands on the blocked state when a check fails", async () => {
  world.periods = [{ ...CLOSED_NOV, state: "OPEN" }];
  world.commands["close.run.open"] = () =>
    succeededReceipt({ run: { run_id: "run-1", fiscal_period_id: CLOSED_NOV.id, row_version: 1 } });
  world.commands["close.readiness.evaluate"] = () =>
    succeededReceipt({
      run_id: "run-1",
      results: [
        { check_key: "suspense-review", kind: "SUSPENSE_REVIEW", level: "HARD", verdict: "FAIL" },
      ],
      hard_blockers: ["suspense-review"],
    });
  renderPage();
  expect(await screen.findByText("Period stays open")).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Review and close" })).toBeNull();
});

// ---------------------------------------------------------------------------
// Checklist setup
// ---------------------------------------------------------------------------

it("offers one action when no checklist exists and shows no stale copy", async () => {
  world.definitions = [];
  renderPage();
  const action = await screen.findByRole("button", { name: "Set up checklist" });
  expect(action).toBeEnabled();
  expect(screen.getByText(/no close checklist yet/i)).toBeInTheDocument();
  expect(screen.queryByText(/No close checklist is configured/)).toBeNull();
});

it("lists the starter checks in words, requires one, and validates sign-offs", async () => {
  const user = userEvent.setup();
  world.definitions = [];
  renderPage();
  await user.click(await screen.findByRole("button", { name: "Set up checklist" }));
  const dialog = await screen.findByRole("dialog");

  const boxes = within(dialog).getAllByRole("checkbox");
  expect(boxes).toHaveLength(5);
  boxes.forEach((box) => expect(box).toBeChecked());
  expect(within(dialog).getAllByText("Must pass")).toHaveLength(2);
  expect(within(dialog).getAllByText("Can be waived")).toHaveLength(3);
  expect(within(dialog).getByLabelText(/Required sign-offs/)).toHaveValue(0);

  const create = within(dialog).getByRole("button", { name: "Create and activate" });
  expect(create).toBeEnabled();

  for (const box of boxes) await user.click(box);
  expect(within(dialog).getByText("Choose at least one check.")).toBeInTheDocument();
  expect(create).toBeDisabled();

  await user.click(boxes[0]!);
  expect(create).toBeEnabled();
  const signoffs = within(dialog).getByLabelText(/Required sign-offs/);
  await user.clear(signoffs);
  await user.type(signoffs, "5");
  expect(within(dialog).getByText(/whole number from 0 to 3/)).toBeInTheDocument();
  expect(create).toBeDisabled();
});

it("creates and activates the chosen checks, then shows the checklist", async () => {
  const user = userEvent.setup();
  world.definitions = [];
  world.commands["close.definition.create"] = () => {
    world.definitions = [ACTIVE_DEFINITION];
    return succeededReceipt({ definition_id: "def-1" });
  };
  world.periods = [{ ...CLOSED_NOV, state: "OPEN" }];
  renderPage();
  await user.click(await screen.findByRole("button", { name: "Set up checklist" }));
  const dialog = await screen.findByRole("dialog");
  await user.click(within(dialog).getAllByRole("checkbox")[4]!);
  await user.click(within(dialog).getByRole("button", { name: "Create and activate" }));

  await waitFor(() => expect(callsTo("close.definition.create")).toHaveLength(1));
  const payload = callsTo("close.definition.create")[0]!.payload as {
    required_signoffs: number;
    activate: boolean;
    checks: { check_key: string }[];
  };
  expect(payload.required_signoffs).toBe(0);
  expect(payload.activate).toBe(true);
  expect(payload.checks).toHaveLength(4);
  expect(payload.checks.map((c) => c.check_key)).not.toContain("control-findings");

  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(await screen.findByText(/Checklist v1/)).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Set up checklist" })).toBeNull();
});

it("says only an owner can set up the checklist when the server denies it", async () => {
  const user = userEvent.setup();
  world.definitions = [];
  world.commands["close.definition.create"] = () => denied("capability:entity:manage");
  renderPage();
  await user.click(await screen.findByRole("button", { name: "Set up checklist" }));
  const dialog = await screen.findByRole("dialog");
  await user.click(within(dialog).getByRole("button", { name: "Create and activate" }));

  expect(
    await within(dialog).findByText("Only a workspace owner can set up the checklist."),
  ).toBeInTheDocument();
  // Still the setup dialog, and nothing was activated.
  expect(screen.getByRole("dialog")).toBeInTheDocument();
  expect(screen.queryByText(/Checklist v1/)).toBeNull();
});

// ---------------------------------------------------------------------------
// Reopen
// ---------------------------------------------------------------------------

async function openReopenDialog(user: ReturnType<typeof userEvent.setup>) {
  // With every period closed the page lands on the closed view for the latest.
  await user.click(await screen.findByRole("button", { name: "Reopen period" }));
  return screen.findByRole("dialog");
}

it("shows the reopen action on a closed period, with no stale copy", async () => {
  renderPage();
  expect(await screen.findByRole("button", { name: "Reopen period" })).toBeInTheDocument();
  expect(screen.queryByText(/no self-serve reopen/i)).toBeNull();
});

it("does not offer a reopen on a locked period", async () => {
  world.periods = [{ ...CLOSED_DEC, state: "LOCKED" }];
  renderPage();
  expect(await screen.findByText(/is locked/)).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Reopen period" })).toBeNull();
});

it("requires a reason, explains the effect, then approves and reopens with the request's own values", async () => {
  const user = userEvent.setup();
  world.commands["close.period.request_reopen"] = (payload) =>
    succeededReceipt({
      approval_id: "approval-1",
      approval_state: "REQUESTED",
      deduplicated: false,
      expected_version: 7,
      reason: payload.reason,
      expires_at: future(24),
    });
  world.commands["workflow.approval.decide"] = () => succeededReceipt({ state: "APPROVED" });
  world.commands["close.period.reopen"] = () => {
    world.periods = [{ ...CLOSED_DEC, state: "OPEN", version: 8 }, CLOSED_NOV];
    return succeededReceipt({ state: "OPEN" });
  };
  renderPage();
  const dialog = await openReopenDialog(user);

  expect(
    within(dialog).getByText(
      "Reopening allows postings and clears sign-offs and readiness results.",
    ),
  ).toBeInTheDocument();
  const request = within(dialog).getByRole("button", { name: "Request reopen" });
  expect(request).toBeDisabled();
  await user.type(within(dialog).getByLabelText(/Reason/), "  Late vendor bill  ");
  expect(request).toBeEnabled();
  await user.click(request);

  const approve = await within(dialog).findByRole("button", { name: "Approve and reopen" });
  expect(within(dialog).getByText(/This request expires on/)).toBeInTheDocument();
  await user.click(approve);

  await waitFor(() => expect(callsTo("close.period.reopen")).toHaveLength(1));
  expect(callsTo("workflow.approval.decide")[0]!.payload).toMatchObject({
    approval_id: "approval-1",
    decision: "APPROVE",
  });
  // EXACTLY what the request returned: the trimmed reason and version 7.
  expect(callsTo("close.period.reopen")[0]!.payload).toEqual({
    fiscal_period_id: CLOSED_DEC.id,
    reason: "Late vendor bill",
    expected_version: 7,
    approval_id: "approval-1",
  });
  expect(await screen.findByText(/2026-12 is open again/)).toBeInTheDocument();
});

it("waits for another approver when this person cannot decide, and can check again", async () => {
  const user = userEvent.setup();
  world.capabilities = ["period:close"];
  world.commands["close.period.request_reopen"] = (payload) =>
    succeededReceipt({
      approval_id: "approval-1",
      approval_state: "REQUESTED",
      expected_version: 7,
      reason: payload.reason,
      expires_at: future(24),
    });
  world.commands["workflow.approval.decide"] = () => succeededReceipt({ state: "APPROVED" });
  renderPage();
  const dialog = await openReopenDialog(user);
  await user.type(within(dialog).getByLabelText(/Reason/), "Late bill");
  await user.click(within(dialog).getByRole("button", { name: "Request reopen" }));

  expect(
    await within(dialog).findByText("Waiting for another person with permission to approve."),
  ).toBeInTheDocument();
  expect(within(dialog).queryByRole("button", { name: "Approve and reopen" })).toBeNull();
  expect(callsTo("workflow.approval.decide")).toHaveLength(0);

  world.approval = { state: "APPROVED", expires_at: future(20) };
  await user.click(within(dialog).getByRole("button", { name: "Check again" }));
  expect(await within(dialog).findByRole("button", { name: "Reopen period" })).toBeInTheDocument();
  expect(within(dialog).getByText("Approved")).toBeInTheDocument();
});

it("falls back to waiting when the server refuses a self-approval", async () => {
  const user = userEvent.setup();
  world.commands["close.period.request_reopen"] = (payload) =>
    succeededReceipt({
      approval_id: "approval-1",
      approval_state: "REQUESTED",
      expected_version: 7,
      reason: payload.reason,
      expires_at: future(24),
    });
  world.commands["workflow.approval.decide"] = () => denied("self_approval");
  renderPage();
  const dialog = await openReopenDialog(user);
  await user.type(within(dialog).getByLabelText(/Reason/), "Late bill");
  await user.click(within(dialog).getByRole("button", { name: "Request reopen" }));
  await user.click(await within(dialog).findByRole("button", { name: "Approve and reopen" }));

  expect(
    await within(dialog).findByText("Waiting for another person with permission to approve."),
  ).toBeInTheDocument();
  expect(callsTo("close.period.reopen")).toHaveLength(0);
});

it("tells the person the period is not closed when the request is refused for that", async () => {
  const user = userEvent.setup();
  world.commands["close.period.request_reopen"] = () => denied("period_not_closed:OPEN");
  renderPage();
  const dialog = await openReopenDialog(user);
  await user.type(within(dialog).getByLabelText(/Reason/), "Late bill");
  await user.click(within(dialog).getByRole("button", { name: "Request reopen" }));

  expect(await within(dialog).findByText(/This period is not closed/)).toBeInTheDocument();
  expect(within(dialog).getByRole("button", { name: "Reload" })).toBeInTheDocument();
  expect(screen.queryByText(/is open again/)).toBeNull();
});

it("asks for a new request when the period version moved before the reopen", async () => {
  const user = userEvent.setup();
  world.commands["close.period.request_reopen"] = (payload) =>
    succeededReceipt({
      approval_id: "approval-1",
      approval_state: "REQUESTED",
      expected_version: 7,
      reason: payload.reason,
      expires_at: future(24),
    });
  world.commands["workflow.approval.decide"] = () => succeededReceipt({ state: "APPROVED" });
  world.commands["close.period.reopen"] = () => denied("source_version_moved", "APPROVAL_STALE");
  renderPage();
  const dialog = await openReopenDialog(user);
  await user.type(within(dialog).getByLabelText(/Reason/), "Late bill");
  await user.click(within(dialog).getByRole("button", { name: "Request reopen" }));
  await user.click(await within(dialog).findByRole("button", { name: "Approve and reopen" }));

  expect(
    await within(dialog).findByText("This period changed since the request. Request again."),
  ).toBeInTheDocument();
  expect(screen.queryByText(/is open again/)).toBeNull();

  // Request again goes back to the form and uses a higher nonce.
  await user.click(within(dialog).getByRole("button", { name: "Request again" }));
  await user.click(await within(dialog).findByRole("button", { name: "Request reopen" }));
  await waitFor(() => expect(callsTo("close.period.request_reopen")).toHaveLength(2));
  const nonces = callsTo("close.period.request_reopen").map((c) => c.payload.request_nonce);
  expect(nonces).toEqual([1, 2]);
});

it("says an approval was already decided", async () => {
  const user = userEvent.setup();
  world.commands["close.period.request_reopen"] = (payload) =>
    succeededReceipt({
      approval_id: "approval-1",
      approval_state: "REQUESTED",
      expected_version: 7,
      reason: payload.reason,
      expires_at: future(24),
    });
  world.commands["workflow.approval.decide"] = () => denied("already_decided");
  renderPage();
  const dialog = await openReopenDialog(user);
  await user.type(within(dialog).getByLabelText(/Reason/), "Late bill");
  await user.click(within(dialog).getByRole("button", { name: "Request reopen" }));
  await user.click(await within(dialog).findByRole("button", { name: "Approve and reopen" }));

  expect(await within(dialog).findByText(/already decided/)).toBeInTheDocument();
  expect(callsTo("close.period.reopen")).toHaveLength(0);
});

it("shows an expired request in plain words", async () => {
  const user = userEvent.setup();
  world.commands["close.period.request_reopen"] = (payload) =>
    succeededReceipt({
      approval_id: "approval-1",
      approval_state: "EXPIRED",
      deduplicated: true,
      expected_version: 7,
      reason: payload.reason,
      expires_at: new Date(Date.now() - 3_600_000).toISOString(),
    });
  renderPage();
  const dialog = await openReopenDialog(user);
  await user.type(within(dialog).getByLabelText(/Reason/), "Late bill");
  await user.click(within(dialog).getByRole("button", { name: "Request reopen" }));

  expect(
    await within(dialog).findByText("This approval expired. Request again."),
  ).toBeInTheDocument();
  expect(within(dialog).getByRole("button", { name: "Request again" })).toBeInTheDocument();
  expect(within(dialog).queryByRole("button", { name: "Approve and reopen" })).toBeNull();
});

// ---------------------------------------------------------------------------
// Fiscal years
// ---------------------------------------------------------------------------

async function openFiscalYearDialog(user: ReturnType<typeof userEvent.setup>) {
  // Fiscal years are one disclosure below the close, not a section of their own.
  await user.click(await screen.findByRole("button", { name: "Fiscal years" }));
  await user.click(await screen.findByRole("button", { name: "Open next fiscal year" }));
  return screen.findByRole("dialog");
}

it("confirms what opening the next year does, then opens it from the latest period end", async () => {
  const user = userEvent.setup();
  world.commands["close.fiscal_year.open"] = () =>
    succeededReceipt({ code: "FY2027", start_date: "2027-01-01", end_date: "2028-01-01" });
  renderPage();
  const toggle = await screen.findByRole("button", { name: "Fiscal years" });
  expect(screen.queryByText("FY2026")).toBeNull();
  await user.click(toggle);
  expect(screen.getByText("FY2026")).toBeInTheDocument();
  await user.click(toggle);
  const dialog = await openFiscalYearDialog(user);
  expect(
    within(dialog).getByText("Opens FY2027 with 12 monthly periods starting Jan 1, 2027."),
  ).toBeInTheDocument();
  await user.click(within(dialog).getByRole("button", { name: "Open FY2027" }));

  await waitFor(() => expect(callsTo("close.fiscal_year.open")).toHaveLength(1));
  expect(callsTo("close.fiscal_year.open")[0]!.payload).toEqual({
    expected_start_date: "2027-01-01",
  });
  expect(await screen.findByText("FY2027 is open.")).toBeInTheDocument();
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
});

it("explains a calendar that moved and offers a reload", async () => {
  const user = userEvent.setup();
  world.commands["close.fiscal_year.open"] = () => denied("calendar_moved:2028-01-01");
  renderPage();
  const dialog = await openFiscalYearDialog(user);
  await user.click(within(dialog).getByRole("button", { name: "Open FY2027" }));

  expect(
    await within(dialog).findByText("Another year was opened already. Reload."),
  ).toBeInTheDocument();
  expect(within(dialog).getByRole("button", { name: "Reload" })).toBeInTheDocument();
  expect(screen.queryByText("FY2027 is open.")).toBeNull();
});

it("explains a calendar that already runs well ahead", async () => {
  const user = userEvent.setup();
  world.commands["close.fiscal_year.open"] = () => denied("calendar_already_far_ahead");
  renderPage();
  const dialog = await openFiscalYearDialog(user);
  await user.click(within(dialog).getByRole("button", { name: "Open FY2027" }));

  expect(
    await within(dialog).findByText("The calendar already runs well ahead."),
  ).toBeInTheDocument();
});
