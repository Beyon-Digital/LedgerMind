import { useCallback } from "react";
import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { resetClientEnvironment } from "@finops/api-client";

import {
  CopilotContextProvider,
  useCopilotOpener,
  useCopilotRecordChip,
  type CopilotRequest,
} from "../../app/copilot-context";
import { clearWorkspace } from "../../lib/active-workspace";
import {
  activityEntry,
  ASHA,
  hoursFromNow,
  install,
  makeWorld,
  refused,
  succeeded,
  type World,
} from "../home/surfaceWorld";
import { AiActivityPage } from "./AiActivityPage";

let client: QueryClient;

function Probe({ onRequest }: { onRequest: (request: CopilotRequest) => void }): React.JSX.Element {
  useCopilotOpener(useCallback((request) => onRequest(request), [onRequest]));
  const chip = useCopilotRecordChip().record;
  return <p data-testid="chip">{chip ? `${chip.kind}:${chip.id}` : "none"}</p>;
}

function renderLog(world: World, onRequest?: (request: CopilotRequest) => void): void {
  install(world);
  client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  render(
    <QueryClientProvider client={client}>
      <CopilotContextProvider>
        {onRequest ? <Probe onRequest={onRequest} /> : null}
        <AiActivityPage />
      </CopilotContextProvider>
    </QueryClientProvider>,
  );
}

beforeEach(() => {
  window.history.replaceState({}, "", "/app/ask/activity");
});
afterEach(() => {
  cleanup();
  client?.clear();
  clearWorkspace();
  resetClientEnvironment();
  vi.restoreAllMocks();
});

const held = (over = {}) =>
  activityEntry({
    kind: "approval",
    outcome: "held",
    outcome_words: "Held and waiting",
    channel: "CHAT",
    channel_words: "Copilot",
    headline: "Create invoice INV-7 for Acme",
    operation: "commercial.document.draft",
    amount: "250.0000",
    rule: null,
    reviewed: null,
    undone: null,
    compensated: null,
    undo: null,
    record: null,
    ran_at: null,
    ...over,
  });

async function chooseFrom(
  user: ReturnType<typeof userEvent.setup>,
  label: string,
  option: string,
): Promise<void> {
  await user.click(screen.getByRole("combobox", { name: label }));
  await user.click(await screen.findByRole("option", { name: option }));
}

describe("AI activity, the list", () => {
  it("lists entries newest first as a table with when, change, channel, amount and outcome in words", async () => {
    renderLog(
      makeWorld({
        activity: [
          activityEntry({ headline: "Post a journal of 1200.0000 INR" }),
          held(),
          activityEntry({
            outcome: "rejected",
            outcome_words: "Rejected by Asha Rao",
            decided: { by: { user_id: ASHA, name: "Asha Rao" }, at: hoursFromNow(-1) },
            headline: "Raise a dispute on invoice 12",
            amount: null,
            currency: null,
            channel: "MCP",
            channel_words: "a tool call over MCP",
            rule: null,
            undo: null,
            record: null,
          }),
        ],
      }),
    );
    const table = await screen.findByRole("table", {
      name: "Changes Copilot tried to make, newest first",
    });
    const columns = within(table)
      .getAllByRole("columnheader")
      .map((c) => c.textContent);
    expect(columns).toEqual(["When", "Change", "Channel", "Amount", "Outcome"]);
    const rows = within(table).getAllByRole("row").slice(1);
    expect(rows).toHaveLength(3);
    expect(rows[0]).toHaveTextContent("Post a journal of 1200.0000 INR");
    expect(rows[0]).toHaveTextContent("REST");
    expect(rows[0]).toHaveTextContent("INR 1200.0000");
    expect(rows[0]).toHaveTextContent("Done on its own");
    expect(rows[1]).toHaveTextContent("Create invoice INV-7 for Acme");
    expect(rows[1]).toHaveTextContent("Chat");
    expect(rows[1]).toHaveTextContent("Held and waiting");
    expect(rows[2]).toHaveTextContent("Rejected by Asha Rao");
    expect(rows[2]).toHaveTextContent("MCP");
    expect(rows[2]).toHaveTextContent("No amount");
    expect(rows[2]).toHaveTextContent(/Decided 1 hour ago/);
  });

  it("right-aligns amounts and keeps their digits exactly as the server sent them", async () => {
    renderLog(
      makeWorld({
        activity: [activityEntry({ amount: "999999999999999999999999.9999", currency: "INR" })],
      }),
    );
    const amount = await screen.findByText("INR 999999999999999999999999.9999");
    const cell = amount.closest("td") as HTMLElement;
    expect(cell.className).toContain("text-right");
    expect(cell.className).toContain("tabular-nums");
    expect(screen.getByRole("columnheader", { name: "Amount" }).className).toContain("text-right");
  });

  it("links an entry to the record it produced and offers Open", async () => {
    renderLog(
      makeWorld({ activity: [activityEntry({ record: { kind: "journal", id: "j-77" } })] }),
    );
    const link = await screen.findByRole("link", { name: "Open" });
    expect(link).toHaveAttribute("href", "/app/tools/journal/j-77");
  });

  it("says in words that identical refused attempts are shown once, with the rule", async () => {
    renderLog(
      makeWorld({
        activity: [
          activityEntry({
            key: "decision:dec-1",
            kind: "decision",
            approval_id: null,
            decision_id: "dec-1",
            outcome: "refused",
            outcome_words: "Refused",
            grouped: true,
            note: "Identical attempts are shown once",
            headline: "Post a journal",
            amount: "99000.0000",
            rule: {
              outcome_words: "Refused",
              rule_words: "Refuse journals over 90000.0000 INR",
              text: "Refused: Refuse journals over 90000.0000 INR",
            },
            undo: null,
            record: null,
            ran_at: null,
          }),
        ],
      }),
    );
    expect(await screen.findByText("Identical attempts are shown once")).toBeVisible();
    expect(screen.getByText("Refused: Refuse journals over 90000.0000 INR")).toBeVisible();
    expect(screen.getByText("Refused", { selector: "[data-slot=badge]" })).toBeVisible();
    expect(screen.queryByRole("button", { name: "Undo" })).not.toBeInTheDocument();
  });

  it("shows an ungated tool call as changed without review, outcome not recorded, no Undo", async () => {
    renderLog(
      makeWorld({
        activity: [
          activityEntry({
            key: "tool:aud-1",
            kind: "tool",
            approval_id: null,
            audit_id: "aud-1",
            operation: "delete_media",
            headline: "Changed without review: delete a vault file",
            outcome: "changed_without_review",
            outcome_words: "Changed without review",
            channel: null,
            channel_words: "a tool call",
            amount: null,
            currency: null,
            rule: null,
            note: "Outcome not recorded",
            record: null,
            ran_at: null,
            started_by: { user_id: ASHA, name: "Asha Rao" },
            undo: {
              available: false,
              reason: "not_recorded",
              words: "Undo is not available",
            },
          }),
        ],
      }),
    );
    expect(await screen.findByText("Changed without review: delete a vault file")).toBeVisible();
    expect(screen.getByText("Outcome not recorded")).toBeVisible();
    expect(screen.getByText("Undo is not available")).toBeVisible();
    expect(screen.getByText("Started by Asha Rao")).toBeVisible();
    expect(screen.getByText("Tool call")).toBeVisible();
    expect(
      screen.getByText("Changed without review", { selector: "[data-slot=badge]" }),
    ).toBeVisible();
    expect(screen.queryByRole("button", { name: "Undo" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Correct" })).not.toBeInTheDocument();
  });

  it("is a stacked list of rows, not a table, when its region is narrow", async () => {
    vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockReturnValue(375);
    renderLog(makeWorld({ activity: [activityEntry({ headline: "Post a journal" }), held()] }));
    expect(await screen.findByText("Post a journal")).toBeVisible();
    expect(screen.queryByRole("table")).not.toBeInTheDocument();
    const rows = screen.getAllByRole("listitem");
    expect(rows).toHaveLength(2);
    expect(rows[0]).toHaveTextContent("Done on its own");
    expect(rows[0]).toHaveTextContent("INR 1200.0000");
    expect(rows[0]).toHaveTextContent("REST");
    expect(rows[1]).toHaveTextContent("Held and waiting");
  });
});

describe("AI activity, states", () => {
  it("says there is nothing yet and offers the autonomy settings", async () => {
    renderLog(makeWorld());
    expect(await screen.findByText(/Nothing yet\./)).toBeVisible();
    expect(screen.getByRole("link", { name: "Review autonomy settings" })).toHaveAttribute(
      "href",
      "/app/ask/settings",
    );
    expect(screen.queryByRole("button", { name: "Clear filters" })).not.toBeInTheDocument();
  });

  it("says why it cannot be read and reads again on Try again", async () => {
    const user = userEvent.setup();
    const world = makeWorld({ fail: new Set(["activity"]), activity: [activityEntry()] });
    renderLog(world);
    expect(await screen.findByRole("alert")).toHaveTextContent("Couldn’t load the activity");
    world.fail.clear();
    await user.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByRole("table")).toBeVisible();
  });

  it("shows a loading placeholder, not stale rows, while the first page is on its way", async () => {
    renderLog(makeWorld({ activity: [activityEntry()] }));
    expect(screen.getByRole("status", { name: "Loading activity" })).toBeVisible();
    expect(await screen.findByRole("table")).toBeVisible();
  });
});

describe("AI activity, filters", () => {
  const mixed = () =>
    makeWorld({
      activity: [
        activityEntry({ headline: "Journal A" }),
        held({ headline: "Invoice B" }),
        activityEntry({
          headline: "Journal C",
          outcome: "failed",
          outcome_words: "Failed",
          channel: "MCP",
        }),
      ],
    });

  it("asks the server for the outcome chosen and lists only what it sends", async () => {
    const user = userEvent.setup();
    const world = mixed();
    renderLog(world);
    await screen.findByText("Journal A");
    await chooseFrom(user, "Outcome", "Held and waiting");
    await waitFor(() => expect(screen.queryByText("Journal A")).not.toBeInTheDocument());
    expect(screen.getByText("Invoice B")).toBeVisible();
    expect(world.activityReads.at(-1)?.get("outcome")).toBe("held");
    expect(world.activityReads.at(-1)?.get("channel")).toBeNull();
  });

  it("filters by channel and by day range, with both days inclusive", async () => {
    const user = userEvent.setup();
    const world = mixed();
    renderLog(world);
    await screen.findByText("Journal A");
    await chooseFrom(user, "Channel", "MCP");
    await waitFor(() => expect(screen.queryByText("Journal A")).not.toBeInTheDocument());
    expect(screen.getByText("Journal C")).toBeVisible();
    expect(world.activityReads.at(-1)?.get("channel")).toBe("MCP");

    expect(
      screen.getByText(/From and To are days in UTC\. The times in the log are in your time zone/),
    ).toBeVisible();
    await user.type(screen.getByLabelText("From (UTC)"), "2026-01-01");
    await user.type(screen.getByLabelText("To (UTC)"), "2026-01-31");
    expect(await screen.findByText("Nothing matches these filters.")).toBeVisible();
    const last = world.activityReads.at(-1);
    expect(last?.get("from")).toBe("2026-01-01");
    expect(last?.get("to")).toBe("2026-01-31");
    expect(last?.get("channel")).toBe("MCP");
  });

  it("says the first day is after the last, sends nothing, and recovers when it is fixed", async () => {
    const user = userEvent.setup();
    const world = mixed();
    renderLog(world);
    await screen.findByText("Journal A");
    const reads = world.activityReads.length;
    await user.type(screen.getByLabelText("To (UTC)"), "2026-01-01");
    await user.type(screen.getByLabelText("From (UTC)"), "2026-02-01");
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "The first day is after the last day.",
    );
    expect(screen.queryByRole("table")).not.toBeInTheDocument();
    await user.clear(screen.getByLabelText("From (UTC)"));
    await waitFor(() => expect(screen.queryByRole("alert")).not.toBeInTheDocument());
    expect(world.activityReads.length).toBeGreaterThan(reads);
    expect(
      world.activityReads.every(
        (q) =>
          !(q.get("from") && q.get("to") && (q.get("from") as string) > (q.get("to") as string)),
      ),
    ).toBe(true);
  });

  it("clears every filter at once", async () => {
    const user = userEvent.setup();
    const world = mixed();
    renderLog(world);
    await screen.findByText("Journal A");
    await chooseFrom(user, "Outcome", "Held and waiting");
    await waitFor(() => expect(screen.queryByText("Journal A")).not.toBeInTheDocument());
    await user.click(screen.getByRole("button", { name: "Clear filters" }));
    expect(await screen.findByText("Journal A")).toBeVisible();
    expect(screen.getByText("Invoice B")).toBeVisible();
    expect(screen.queryByRole("button", { name: "Clear filters" })).not.toBeInTheDocument();
  });

  it("offers every outcome the server names, in words", async () => {
    const user = userEvent.setup();
    renderLog(mixed());
    await screen.findByText("Journal A");
    await user.click(screen.getByRole("combobox", { name: "Outcome" }));
    const options = (await screen.findAllByRole("option")).map((o) => o.textContent);
    expect(options).toEqual([
      "Any outcome",
      "Done on its own",
      "Undone",
      "Reversed separately",
      "Approved by a person",
      "Approved but not run",
      "Held and waiting",
      "Rejected by a person",
      "Expired",
      "Failed",
      "Refused",
      "Stopped before review",
      "Changed without review",
    ]);
  });
});

describe("AI activity, paging", () => {
  const many = (n: number) =>
    Array.from({ length: n }, (_, i) => activityEntry({ headline: `Entry number ${i + 1}` }));

  it("loads the next page by the server's cursor with no duplicate and no gap", async () => {
    const user = userEvent.setup();
    const world = makeWorld({ activity: many(60) });
    renderLog(world);
    await screen.findByText("Entry number 1");
    expect(screen.getAllByRole("row")).toHaveLength(26);
    expect(screen.queryByText("Entry number 26")).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Show more" }));
    await screen.findByText("Entry number 26");
    expect(screen.getAllByRole("row")).toHaveLength(51);
    expect(world.activityReads.at(-1)?.get("cursor")).toBe("25");
    await user.click(screen.getByRole("button", { name: "Show more" }));
    await screen.findByText("Entry number 60");
    const headlines = screen
      .getAllByText(/^Entry number \d+$/)
      .map((node) => Number(node.textContent?.replace("Entry number ", "")));
    expect(headlines).toEqual(Array.from({ length: 60 }, (_, i) => i + 1));
    expect(screen.queryByRole("button", { name: "Show more" })).not.toBeInTheDocument();
  });

  it("keeps following the cursor through empty pages when a filter matches rarely", async () => {
    const world = makeWorld({
      activity: [...many(7), held({ headline: "The one held entry" })],
      activityScan: 3,
    });
    renderLog(world);
    await userEvent.setup().click(await screen.findByRole("combobox", { name: "Outcome" }));
    await userEvent.setup().click(await screen.findByRole("option", { name: "Held and waiting" }));
    expect(await screen.findByText("The one held entry")).toBeVisible();
    // 8 entries scanned 3 at a time: the held one is in the third window.
    const filtered = world.activityReads.filter((q) => q.get("outcome") === "held");
    expect(filtered.map((q) => q.get("cursor"))).toEqual([null, "3", "6"]);
  });

  it("says nothing matches once the whole history has been searched", async () => {
    const world = makeWorld({ activity: many(7), activityScan: 3 });
    renderLog(world);
    const user = userEvent.setup();
    await user.click(await screen.findByRole("combobox", { name: "Outcome" }));
    await user.click(await screen.findByRole("option", { name: "Expired" }));
    expect(await screen.findByText("Nothing matches these filters.")).toBeVisible();
    expect(screen.queryByRole("button", { name: "Show more" })).not.toBeInTheDocument();
  });

  it("keeps the entries it has and says some could not load when a later page fails", async () => {
    const user = userEvent.setup();
    const world = makeWorld({ activity: many(40), fail: new Set(["activity_next"]) });
    renderLog(world);
    await screen.findByText("Entry number 1");
    await user.click(screen.getByRole("button", { name: "Show more" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "Some entries couldn’t load. The ones that did are shown.",
    );
    expect(screen.getByText("Entry number 25")).toBeVisible();
    world.fail.clear();
    await user.click(screen.getByRole("button", { name: "Try again" }));
    await screen.findByText("Entry number 40");
  });
});

describe("AI activity, actions it shares with Done for you", () => {
  it("undoes a write that ran on its own through the same dialog and refreshes the log", async () => {
    const user = userEvent.setup();
    const world = makeWorld({
      activity: [activityEntry({ headline: "Post a journal of 1200.0000 INR" })],
    });
    world.commands["agent.activity.undo"] = () => {
      const entry = world.activity[0]!;
      world.activity = [
        {
          ...entry,
          outcome: "undone",
          outcome_words: "Undone",
          undone: {
            by: { user_id: "u-me", name: "Me" },
            at: hoursFromNow(0),
            record: { kind: "journal", id: "rev-1" },
          },
          undo: { available: false, reason: "compensated", words: "Already undone" },
        },
      ];
      return succeeded({ approval_id: entry.approval_id, already: false, state: "undone" });
    };
    renderLog(world);
    await user.click(await screen.findByRole("button", { name: "Undo" }));
    const dialog = await screen.findByRole("dialog", { name: "Undo this change?" });
    await user.click(within(dialog).getByRole("button", { name: "Undo this change" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(world.calls.map((c) => c.path.split("/").at(-1))).toContain("agent.activity.undo");
    const row = (await screen.findAllByRole("row"))[1] as HTMLElement;
    await waitFor(() => expect(row).toHaveTextContent("Undone"));
    expect(within(row).getByRole("link", { name: "Open the reversal" })).toHaveAttribute(
      "href",
      "/app/tools/journal/rev-1",
    );
    expect(within(row).queryByRole("button", { name: "Undo" })).not.toBeInTheDocument();
  });

  it("marks a write as looking right, once, from the log", async () => {
    const user = userEvent.setup();
    const world = makeWorld({ activity: [activityEntry()] });
    renderLog(world);
    await user.click(await screen.findByRole("button", { name: "Looks right" }));
    await waitFor(() => expect(world.calls).toHaveLength(1));
    expect(world.calls[0]?.path).toMatch(/\/commands\/agent\.activity\.acknowledge$/);
  });

  it("says a missing permission in words when marking is refused", async () => {
    const user = userEvent.setup();
    const world = makeWorld({ activity: [activityEntry()] });
    world.commands["agent.activity.acknowledge"] = () => refused("capability:ledger:write");
    renderLog(world);
    await user.click(await screen.findByRole("button", { name: "Looks right" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "You don’t have permission to mark this as reviewed",
    );
  });

  it("hands the write to Copilot to correct with the ai_action reference", async () => {
    const user = userEvent.setup();
    const requests: CopilotRequest[] = [];
    const entry = activityEntry({ headline: "Post a journal of 1200.0000 INR" });
    renderLog(makeWorld({ activity: [entry] }), (request) => requests.push(request));
    await user.click(await screen.findByRole("button", { name: "Correct" }));
    expect(requests).toHaveLength(1);
    expect(screen.getByTestId("chip")).toHaveTextContent(`ai_action:${entry.approval_id}`);
  });

  it("offers none of the three on a write a person decided, and says why Undo is not on offer for a write with no compensator", async () => {
    renderLog(
      makeWorld({
        activity: [
          activityEntry({
            headline: "Approved write",
            outcome: "approved",
            outcome_words: "Approved by Asha Rao",
            undo: null,
          }),
          activityEntry({
            headline: "Ran with nothing to undo it",
            undo: {
              available: false,
              reason: "no_compensator",
              words: "Undo is not available for this kind of change; use Correct",
            },
          }),
        ],
      }),
    );
    await screen.findByText("Approved write");
    const [approved, ran] = screen.getAllByRole("row").slice(1) as [HTMLElement, HTMLElement];
    expect(within(approved).queryByRole("button")).not.toBeInTheDocument();
    expect(within(ran).queryByRole("button", { name: "Undo" })).not.toBeInTheDocument();
    expect(within(ran).getByText(/use Correct/)).toBeVisible();
    expect(within(ran).getByRole("button", { name: "Correct" })).toBeVisible();
  });
});
