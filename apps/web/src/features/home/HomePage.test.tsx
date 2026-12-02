import { useCallback } from "react";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { resetClientEnvironment, type Overview } from "@finops/api-client";

import {
  CopilotContextProvider,
  useCopilotOpener,
  useCopilotRecordChip,
  type CopilotRequest,
} from "../../app/copilot-context";
import { clearWorkspace } from "../../lib/active-workspace";
import { displayMoney } from "../../lib/finance";
import { workspaceKeys } from "../../lib/query";
import {
  ASHA,
  BOOK,
  comingItem,
  doneItem,
  hoursFromNow,
  install,
  makeWorld,
  needItem,
  refused,
  refusedOverHttp,
  succeeded,
  ME,
  type World,
} from "./surfaceWorld";
import { HomePage } from "./HomePage";

let client: QueryClient;

function overview(over: Partial<Overview> = {}): Overview {
  return {
    total_assets: "0.0000",
    receivables: "0.0000",
    receivable_count: 0,
    payables: "0.0000",
    payable_count: 0,
    net_income: "0.0000",
    money_in: "0.0000",
    money_out: "0.0000",
    chart: [],
    activity: [],
    ...over,
  };
}

/** Records what Copilot was asked to open, and what its chip then names. */
function Probe({ onRequest }: { onRequest: (request: CopilotRequest) => void }): React.JSX.Element {
  useCopilotOpener(useCallback((request) => onRequest(request), [onRequest]));
  const chip = useCopilotRecordChip().record;
  return <p data-testid="chip">{chip ? `${chip.kind}:${chip.id}` : "none"}</p>;
}

function renderHome(
  world: World,
  options: { overview?: Overview; onRequest?: (request: CopilotRequest) => void } = {},
): void {
  install(world);
  client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  client.setQueryData(workspaceKeys.overview(), options.overview ?? overview());
  client.setQueryData(workspaceKeys.entityProfile(), { functional_currency: "INR" });
  render(
    <QueryClientProvider client={client}>
      <CopilotContextProvider>
        {options.onRequest ? <Probe onRequest={options.onRequest} /> : null}
        <HomePage />
      </CopilotContextProvider>
    </QueryClientProvider>,
  );
}

beforeEach(() => {
  window.history.replaceState({}, "", "/app/home");
});
afterEach(() => {
  cleanup();
  client?.clear();
  clearWorkspace();
  resetClientEnvironment();
  vi.restoreAllMocks();
});

const section = (name: string) => screen.getByRole("region", { name });

describe("exact recent activity rendering", () => {
  function renderActivity(amount: string, netIncome = "0.0000"): void {
    renderHome(makeWorld(), {
      overview: overview({
        net_income: netIncome,
        activity: [
          {
            id: "synthetic-line",
            journal_entry_id: "synthetic-journal",
            posted_at: "2026-10-25T12:00:00+00:00",
            description: "Synthetic posted activity",
            account_name: "Synthetic account",
            debit_amount: amount,
            credit_amount: "0.0000",
          },
        ],
      }),
    });
  }

  it.each([
    ["12500.0000", "12,500.0000"],
    ["-12500.1250", "-12,500.1250"],
    ["999999999999999999999999.9999", "999,999,999,999,999,999,999,999.9999"],
    ["0.0001", "0.0001"],
  ])("preserves %s through the real journal rollup and UI", async (wire, expected) => {
    renderActivity(wire);
    const amount = await screen.findByText(expected, { exact: true });
    expect(amount).toBeVisible();
    expect(amount.closest("a")).toHaveTextContent("Synthetic posted activity");
  });

  it("keeps raw wire validation strict instead of guessing currency or locale separators", () => {
    for (const invalidWire of ["12,500.0000", "₹12,500.0000", "12.500,0000", "USD 12500.0000"]) {
      expect(displayMoney(invalidWire)).toBe("—");
    }
  });

  it("shows the books' balances as the server's exact strings with the book currency code", () => {
    renderActivity("0.0000", "999999999999999.9999");
    const books = section("Your books");
    expect(within(books).getByText("INR 999999999999999.9999")).toBeVisible();
    expect(within(books).getByRole("link", { name: "Net income" })).toHaveAttribute(
      "href",
      "/app/tools/reports",
    );
    expect(within(books).getByRole("link", { name: "Customers owe you" })).toHaveAttribute(
      "href",
      "/app/money/incoming",
    );
  });
});

describe("Home", () => {
  it("shows Needs you, Done for you, Coming up and then Your books, in that order", async () => {
    renderHome(
      makeWorld({
        needs: [needItem()],
        done: [doneItem()],
        unreviewed: 1,
        coming: [comingItem()],
      }),
    );
    await screen.findByText("Approve reopening a closed period");
    const headings = screen.getAllByRole("heading", { level: 2 }).map((h) => h.textContent);
    expect(headings).toEqual(["Needs you", "Done for you", "Coming up", "Your books"]);
    expect(screen.getByRole("heading", { level: 1, name: "Home" })).toBeVisible();
  });

  it("has no filled primary action: Copilot's entry is the shell's control", async () => {
    renderHome(makeWorld({ needs: [needItem()], done: [doneItem()], coming: [comingItem()] }));
    await screen.findByText("Approve reopening a closed period");
    await screen.findByText("Post a journal of 1200.0000 INR dated 2026-11-18");
    const filled = Array.from(document.querySelectorAll("button, a")).filter((el) =>
      el.className.split(/\s+/).includes("bg-accent"),
    );
    expect(filled).toHaveLength(0);
  });

  it("shows the first five Needs-you rows, the count in text, and See all to Tasks", async () => {
    const needs = Array.from({ length: 7 }, (_, i) =>
      needItem({
        key: `approval:n${i}`,
        id: `n${i}`,
        title: `Request ${i}`,
        decide: { kind: "none", why: "Open the record to decide this" },
      }),
    );
    renderHome(makeWorld({ needs }));
    const needsYou = section("Needs you");
    expect(await within(needsYou).findByText("Request 0")).toBeVisible();
    expect(within(needsYou).getAllByRole("listitem")).toHaveLength(5);
    expect(within(needsYou).queryByText("Request 5")).not.toBeInTheDocument();
    expect(within(needsYou).getByText("7 waiting")).toBeVisible();
    expect(within(needsYou).getByRole("link", { name: "See all 7" })).toHaveAttribute(
      "href",
      "/app/tasks",
    );
  });

  it("keeps what a held change does behind a disclosure on Home, with the decision in view", async () => {
    renderHome(
      makeWorld({
        needs: [
          needItem({
            key: "approval:held-1",
            id: "held-1",
            title: "Review a change Copilot wants to make",
            readable: doneItem().readable,
            waiting_reason: {
              code: "policy_hold",
              words: "Held: every action waits for a person (Review everything)",
            },
            decide: {
              kind: "reject_only",
              why: "Approving here would not run it",
              reject: { via: "workflow.approval.decide", id: "held-1" },
              ask_copilot: { kind: "ai_action", id: "held-1" },
            },
          }),
        ],
      }),
    );
    const needsYou = section("Needs you");
    expect(await within(needsYou).findByText("What it changes")).toBeVisible();
    expect(within(needsYou).getByText("No ledger account is touched.")).not.toBeVisible();
    expect(within(needsYou).getByText("Approving here would not run it")).toBeVisible();
    expect(within(needsYou).getByRole("button", { name: "Reject" })).toBeEnabled();
    expect(within(needsYou).queryByRole("button", { name: "Approve" })).not.toBeInTheDocument();
  });

  it("says once that nothing needs you, and leaves the empty sections out", async () => {
    renderHome(makeWorld());
    expect(await screen.findByText("Nothing needs you.")).toBeVisible();
    for (const name of ["Needs you", "Done for you", "Coming up"]) {
      expect(screen.queryByRole("heading", { name })).not.toBeInTheDocument();
    }
    expect(screen.getByRole("heading", { name: "Your books" })).toBeVisible();
  });

  it("shows only the sections that have something in them", async () => {
    renderHome(makeWorld({ needs: [needItem()] }));
    expect(await screen.findByRole("heading", { name: "Needs you" })).toBeVisible();
    expect(screen.queryByText("Nothing needs you.")).not.toBeInTheDocument();
    // The other two show while they load, then leave when they turn out empty.
    await waitFor(() => {
      expect(screen.queryByRole("heading", { name: "Done for you" })).not.toBeInTheDocument();
      expect(screen.queryByRole("heading", { name: "Coming up" })).not.toBeInTheDocument();
    });
  });

  it("shows a skeleton and then a specific error with a retry in each section on its own", async () => {
    const world = makeWorld({
      needs: [needItem()],
      done: [doneItem()],
      coming: [comingItem()],
      fail: new Set(["done", "coming"]),
    });
    renderHome(world);
    expect(screen.getByRole("status", { name: "Loading what needs you" })).toBeVisible();
    expect(screen.getByRole("status", { name: "Loading what Copilot did" })).toBeVisible();
    expect(screen.getByRole("status", { name: "Loading what is coming up" })).toBeVisible();
    expect(await screen.findByText("Approve reopening a closed period")).toBeVisible();
    expect(await within(section("Done for you")).findByRole("alert")).toHaveTextContent(
      /Couldn’t load what Copilot did/,
    );
    expect(await within(section("Coming up")).findByRole("alert")).toHaveTextContent(
      /Couldn’t load what is coming up/,
    );
    world.fail.clear();
    await userEvent.click(
      within(section("Done for you")).getByRole("button", { name: "Try again" }),
    );
    await userEvent.click(within(section("Coming up")).getByRole("button", { name: "Try again" }));
    expect(
      await within(section("Done for you")).findByText(
        "Post a journal of 1200.0000 INR dated 2026-11-18",
      ),
    ).toBeVisible();
    expect(await within(section("Coming up")).findByText(/Bill VB-9/)).toBeVisible();
  });
});

describe("Done for you", () => {
  it("lists what ran on its own with the rule, the channel, the amount and the state in words", async () => {
    renderHome(makeWorld({ done: [doneItem()], unreviewed: 1 }));
    const done = section("Done for you");
    expect(
      await within(done).findByText("Post a journal of 1200.0000 INR dated 2026-11-18"),
    ).toBeVisible();
    expect(within(done).getByText("INR 1200.0000")).toBeVisible();
    expect(
      within(done).getByText(
        "Done on its own: Post journals up to 5000.0000 INR in an open period",
      ),
    ).toBeVisible();
    expect(within(done).getByText(/By a tool call over REST · Ran 5 hours ago/)).toBeVisible();
    expect(within(done).getByText("Done")).toBeVisible();
    expect(within(done).getByText("1 to check")).toBeVisible();
    // What changed is one click away, closed, and never raw JSON.
    expect(within(done).getByText("What changed")).toBeVisible();
    expect(document.querySelector("pre")).toBeNull();
  });

  it("puts the rows nobody has checked first, then the rest", async () => {
    renderHome(
      makeWorld({
        done: [
          doneItem({
            approval_id: "r1",
            state: "reviewed",
            state_words: "Reviewed",
            reviewed: { by: { user_id: ASHA, name: "Asha" }, at: hoursFromNow(-1) },
            amount: "7.0000",
          }),
          doneItem({ approval_id: "n1", amount: "8.0000" }),
        ],
      }),
    );
    const done = section("Done for you");
    await within(done).findByText("INR 8.0000");
    const rows = within(done).getAllByRole("listitem");
    expect(rows[0]).toHaveTextContent("INR 8.0000");
    expect(rows[1]).toHaveTextContent("INR 7.0000");
    expect(rows[1]).toHaveTextContent("Reviewed by Asha, 1 hour ago");
  });

  it("says in words how an item stands: undone by whom and when, reversed separately, discarded", async () => {
    renderHome(
      makeWorld({
        done: [
          doneItem({
            approval_id: "u1",
            amount: "1.0000",
            state: "undone",
            state_words: "Undone",
            undone: {
              by: { user_id: ME, name: "Me" },
              at: hoursFromNow(-2),
              record: { kind: "journal", id: "j9" },
            },
            compensated: null,
            undo: { available: false, reason: "compensated", words: "Already undone" },
            record: { kind: "journal", id: "ju" },
          }),
          doneItem({
            approval_id: "s1",
            amount: "2.0000",
            state: "reversed_separately",
            state_words: "Reversed separately",
            compensated: {
              by: { user_id: ASHA, name: "Asha" },
              at: hoursFromNow(-30),
              record: { kind: "journal", id: "j8" },
            },
            undo: { available: false, reason: "compensated", words: "Already undone" },
            record: { kind: "journal", id: "js" },
          }),
          doneItem({
            approval_id: "x1",
            amount: "3.0000",
            operation: "commercial.document.draft",
            state: "discarded",
            state_words: "Discarded",
            compensated: {
              by: { user_id: ASHA, name: "Asha" },
              at: hoursFromNow(-3),
              record: { kind: "document", id: "h1" },
            },
            record: { kind: "document", id: "h1" },
            undo: { available: false, reason: "compensated", words: "Already undone" },
          }),
        ],
      }),
    );
    const done = section("Done for you");
    expect(await within(done).findByText("Undone by you, 2 hours ago")).toBeVisible();
    expect(within(done).getByText("Reversed separately by Asha, yesterday")).toBeVisible();
    expect(within(done).getByText("Discarded by Asha, 3 hours ago")).toBeVisible();
    // Nothing is left to undo or to mark, and a discarded draft has no link.
    expect(within(done).queryByRole("button", { name: "Undo" })).not.toBeInTheDocument();
    expect(within(done).queryByRole("button", { name: "Looks right" })).not.toBeInTheDocument();
    const links = within(done)
      .getAllByRole("link", { name: "Open" })
      .map((a) => a.getAttribute("href"));
    expect(links).toEqual(["/app/tools/journal/ju", "/app/tools/journal/js"]);
    // The record the undo or the separate reversal wrote has its own link.
    const reversals = within(done)
      .getAllByRole("link", { name: "Open the reversal" })
      .map((a) => a.getAttribute("href"));
    expect(reversals).toEqual(["/app/tools/journal/j9", "/app/tools/journal/j8"]);
  });

  it("says why Undo is not offered, and still offers Correct and Looks right", async () => {
    renderHome(
      makeWorld({
        done: [
          doneItem({
            approval_id: "t1",
            undo: {
              available: false,
              reason: "journal_carries_tax",
              words: "This journal carries tax; undo it with Correct",
            },
          }),
          doneItem({
            approval_id: "n1",
            amount: "9.0000",
            undo: {
              available: false,
              reason: "no_compensator",
              words: "Undo is not available for this kind of change; use Correct",
            },
          }),
          doneItem({
            approval_id: "p1",
            amount: "6.0000",
            undo: {
              available: false,
              reason: "missing_capability",
              words: "Undo needs permission to adjust journals",
            },
          }),
        ],
      }),
    );
    const done = section("Done for you");
    expect(
      await within(done).findByText("This journal carries tax; undo it with Correct"),
    ).toBeVisible();
    expect(
      within(done).getByText("Undo is not available for this kind of change; use Correct"),
    ).toBeVisible();
    expect(within(done).getByText("Undo needs permission to adjust journals")).toBeVisible();
    expect(within(done).queryByRole("button", { name: "Undo" })).not.toBeInTheDocument();
    expect(within(done).getAllByRole("button", { name: "Correct" })).toHaveLength(3);
    expect(within(done).getAllByRole("button", { name: "Looks right" })).toHaveLength(3);
  });

  it("opens Copilot on the change for Correct, changing nothing by itself", async () => {
    const requests: CopilotRequest[] = [];
    const world = makeWorld({ done: [doneItem({ approval_id: "ap-9" })] });
    renderHome(world, { onRequest: (r) => requests.push(r) });
    await userEvent.click(
      await within(section("Done for you")).findByRole("button", { name: "Correct" }),
    );
    expect(requests).toEqual([
      {
        record: {
          kind: "ai_action",
          id: "ap-9",
          label: "Post a journal of 1200.0000 INR dated 2026-11-18",
        },
      },
    ]);
    expect(screen.getByTestId("chip")).toHaveTextContent("ai_action:ap-9");
    expect(world.calls).toHaveLength(0);
  });

  it("marks an item reviewed once, and it stays listed as reviewed", async () => {
    const world = makeWorld({
      done: [doneItem()],
      unreviewed: 1,
      commands: {
        "agent.activity.acknowledge": () => {
          world.done = [
            doneItem({
              state: "reviewed",
              state_words: "Reviewed",
              reviewed: { by: { user_id: ME, name: "Me" }, at: new Date().toISOString() },
            }),
          ];
          world.unreviewed = 0;
          return succeeded({ approval_id: "d1", already: false, by: ME, at: "now" });
        },
      },
    });
    renderHome(world);
    const done = section("Done for you");
    await userEvent.click(await within(done).findByRole("button", { name: "Looks right" }));
    expect(await within(done).findByText("Reviewed by you, just now")).toBeVisible();
    expect(within(done).queryByRole("button", { name: "Looks right" })).not.toBeInTheDocument();
    expect(within(done).queryByText("1 to check")).not.toBeInTheDocument();
    // It is still listed, and still undoable: reviewing hides nothing.
    expect(within(done).getByRole("button", { name: "Undo" })).toBeVisible();
    expect(world.calls).toHaveLength(1);
    expect(world.calls[0]?.path).toMatch(/\/commands\/agent\.activity\.acknowledge$/);
    expect(world.calls[0]?.body).toMatchObject({ payload: { approval_id: "d1" } });
  });

  it("keeps a row where the person acted when it moves from unchecked to reviewed", async () => {
    const rows = Array.from({ length: 8 }, (_, i) =>
      doneItem({ approval_id: `i${i}`, amount: `${i + 1}.0000` }),
    );
    const world = makeWorld({
      done: rows,
      unreviewed: 8,
      commands: {
        "agent.activity.acknowledge": () => {
          world.done = rows.map((row, i) =>
            i === 1
              ? {
                  ...row,
                  state: "reviewed" as const,
                  state_words: "Reviewed",
                  reviewed: { by: { user_id: ME, name: "Me" }, at: new Date().toISOString() },
                }
              : row,
          );
          return succeeded({ approval_id: "i1", already: false, by: ME, at: "now" });
        },
      },
    });
    renderHome(world);
    const done = section("Done for you");
    await within(done).findByText("INR 1.0000");
    const second = within(done).getAllByRole("listitem")[1] as HTMLElement;
    await userEvent.click(within(second).getByRole("button", { name: "Looks right" }));
    expect(await within(second).findByText("Reviewed by you, just now")).toBeVisible();
    await waitFor(() => expect(world.calls).toHaveLength(1));
    const after = within(done).getAllByRole("listitem");
    expect(after[1]).toHaveTextContent("INR 2.0000");
    expect(after[1]).toHaveTextContent("Reviewed by you, just now");
  });

  it("uses a fresh key for each attempt, so a second person's click is theirs", async () => {
    const keys: string[] = [];
    const world = makeWorld({
      done: [doneItem()],
      commands: {
        "agent.activity.acknowledge": (_payload, key) => {
          keys.push(key);
          return refusedOverHttp("scope:ledger:write");
        },
      },
    });
    renderHome(world);
    const done = section("Done for you");
    await userEvent.click(await within(done).findByRole("button", { name: "Looks right" }));
    expect(await within(done).findByRole("alert")).toHaveTextContent(
      /You don’t have permission to mark this as reviewed/,
    );
    await userEvent.click(within(done).getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(keys).toHaveLength(2));
    expect(keys[0]).not.toBe(keys[1]);
  });

  it("shows more rows a few at a time and fetches the next page when they run out", async () => {
    const done = Array.from({ length: 7 }, (_, i) =>
      doneItem({ approval_id: `i${i}`, amount: `${i + 1}.0000` }),
    );
    renderHome(makeWorld({ done, pageSize: 3 }));
    const list = section("Done for you");
    await within(list).findByText("INR 1.0000");
    expect(within(list).getAllByRole("listitem")).toHaveLength(3);
    await userEvent.click(within(list).getByRole("button", { name: "Show more" }));
    await waitFor(() => expect(within(list).getAllByRole("listitem")).toHaveLength(6));
    await userEvent.click(within(list).getByRole("button", { name: "Show more" }));
    await waitFor(() => expect(within(list).getAllByRole("listitem")).toHaveLength(7));
    expect(within(list).queryByRole("button", { name: "Show more" })).not.toBeInTheDocument();
  });

  it("says when a later page could not load and keeps the rows that did", async () => {
    const done = Array.from({ length: 4 }, (_, i) =>
      doneItem({ approval_id: `i${i}`, amount: `${i + 1}.0000` }),
    );
    const world = makeWorld({ done, pageSize: 2, fail: new Set(["done_next"]) });
    renderHome(world);
    const list = section("Done for you");
    await within(list).findByText("INR 1.0000");
    await userEvent.click(within(list).getByRole("button", { name: "Show more" }));
    expect(await within(list).findByRole("alert")).toHaveTextContent(
      "Some items couldn’t load. The ones that did are shown.",
    );
    expect(within(list).getByText("INR 1.0000")).toBeVisible();
  });
});

describe("Undo", () => {
  const OPEN_NOV = {
    name: "2026-11",
    start_date: "2026-11-01",
    end_date: "2026-12-01",
    state: "OPEN",
  };
  const undone = () =>
    doneItem({
      state: "undone",
      state_words: "Undone",
      undone: {
        by: { user_id: ME, name: "Me" },
        at: new Date().toISOString(),
        record: { kind: "journal", id: "j2" },
      },
      undo: { available: false, reason: "compensated", words: "Already undone" },
    });
  const undoResult = (already = false) =>
    succeeded({
      approval_id: "d1",
      already,
      state: "undone",
      state_words: "Undone",
      by: already ? ASHA : ME,
      at: hoursFromNow(-0.1),
      compensating_record: { kind: "journal", id: "j2" },
    });

  async function openUndo(): Promise<HTMLElement> {
    await userEvent.click(
      await within(section("Done for you")).findByRole("button", { name: "Undo" }),
    );
    return screen.findByRole("dialog", { name: "Undo this change?" });
  }

  it("says what it will do before anything is written, and uses the default date unless one is chosen", async () => {
    const world = makeWorld({
      done: [doneItem()],
      periods: [OPEN_NOV],
      commands: {
        "agent.activity.undo": () => {
          world.done = [undone()];
          return undoResult();
        },
      },
    });
    renderHome(world);
    const dialog = await openUndo();
    expect(within(dialog).getByText(/posts a reversing journal/)).toBeVisible();
    expect(within(dialog).getByText("INR 1200.0000")).toBeVisible();
    // The open periods are read and bound the date before anything is written.
    await waitFor(() =>
      expect(within(dialog).getByLabelText("Date of the reversal")).toHaveAttribute(
        "min",
        "2026-11-01",
      ),
    );
    expect(world.calls).toHaveLength(0);

    await userEvent.click(within(dialog).getByRole("button", { name: "Undo this change" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(world.calls).toHaveLength(1);
    expect(world.calls[0]?.path).toMatch(/\/commands\/agent\.activity\.undo$/);
    // No date sent: the server uses the original's date when its period is open.
    expect(world.calls[0]?.body).toMatchObject({ payload: { approval_id: "d1" } });
    expect(JSON.stringify(world.calls[0]?.body)).not.toContain("accounting_date");
    // The compensator runs against a book, and the server binds one only from
    // the header: without it a journal Undo is refused as `book_unresolved`.
    expect(world.calls[0]?.headers["x-book-id"]).toBe(BOOK);
    // The original stays listed, now reading as undone.
    expect(await within(section("Done for you")).findByText(/^Undone by you/)).toBeVisible();
    expect(
      within(section("Done for you")).queryByRole("button", { name: "Undo" }),
    ).not.toBeInTheDocument();
  });

  it("limits the date to an open period, in the half-open sense, before asking the server", async () => {
    const world = makeWorld({ done: [doneItem()], periods: [OPEN_NOV] });
    renderHome(world);
    const dialog = await openUndo();
    const input = await within(dialog).findByLabelText("Date of the reversal");
    await waitFor(() => expect(input).toHaveAttribute("min", "2026-11-01"));
    expect(input).toHaveAttribute("max", "2026-11-30");
    const confirm = within(dialog).getByRole("button", { name: "Undo this change" });

    fireEvent.change(input, { target: { value: "2026-03-15" } });
    expect(await within(dialog).findByText(/not in an open period/)).toBeVisible();
    expect(confirm).toBeDisabled();
    // A period ends the day before the next begins: its end date is not in it.
    fireEvent.change(input, { target: { value: "2026-12-01" } });
    expect(confirm).toBeDisabled();
    fireEvent.change(input, { target: { value: "2026-11-30" } });
    expect(within(dialog).queryByText(/not in an open period/)).not.toBeInTheDocument();
    expect(confirm).toBeEnabled();
    expect(world.calls).toHaveLength(0);
  });

  it("names the period when the server refuses the date, writes nothing, and retries with a fresh key", async () => {
    const keys: string[] = [];
    const world = makeWorld({
      done: [doneItem()],
      periods: [OPEN_NOV],
      commands: {
        "agent.activity.undo": (payload, key) => {
          keys.push(key);
          if (payload["accounting_date"] === "2026-11-05") {
            return refusedOverHttp("period:p-3:state=CLOSED:name=2026-11");
          }
          world.done = [undone()];
          return undoResult();
        },
      },
    });
    renderHome(world);
    const dialog = await openUndo();
    const input = await within(dialog).findByLabelText("Date of the reversal");
    fireEvent.change(input, { target: { value: "2026-11-05" } });
    await userEvent.click(within(dialog).getByRole("button", { name: "Undo this change" }));

    expect(await within(dialog).findByRole("alert")).toHaveTextContent(
      "The period 2026-11 is not open. Choose a date in an open period.",
    );
    expect(dialog).toBeVisible();
    expect(world.done[0]?.state).toBe("done");

    fireEvent.change(input, { target: { value: "2026-11-20" } });
    expect(within(dialog).queryByRole("alert")).not.toBeInTheDocument();
    await userEvent.click(within(dialog).getByRole("button", { name: "Undo this change" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(keys).toHaveLength(2);
    expect(keys[0]).not.toBe(keys[1]);
    expect(world.calls[1]?.body).toMatchObject({
      payload: { approval_id: "d1", accounting_date: "2026-11-20" },
    });
  });

  it("answers Already undone, with who and when, when someone got there first", async () => {
    const world = makeWorld({
      done: [doneItem()],
      commands: {
        "agent.activity.undo": () => {
          world.done = [
            doneItem({
              state: "undone",
              state_words: "Undone",
              undone: {
                by: { user_id: ASHA, name: "Asha" },
                at: hoursFromNow(-0.1),
                record: { kind: "journal", id: "j2" },
              },
              undo: { available: false, reason: "compensated", words: "Already undone" },
            }),
          ];
          return undoResult(true);
        },
      },
    });
    renderHome(world);
    const dialog = await openUndo();
    await userEvent.click(within(dialog).getByRole("button", { name: "Undo this change" }));

    const already = await screen.findByRole("dialog", { name: "Already undone" });
    expect(within(already).getByRole("status")).toHaveTextContent(
      "Someone got there first, so nothing was changed. Undone by Asha, 6 minutes ago.",
    );
    // The list refreshes behind it, yet the answer stays until it is closed.
    await waitFor(() => expect(world.done[0]?.state).toBe("undone"));
    expect(screen.getByRole("dialog", { name: "Already undone" })).toBeVisible();
    await userEvent.click(within(already).getByRole("button", { name: "Done" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(await within(section("Done for you")).findByText(/^Undone by Asha/)).toBeVisible();
  });

  it("keeps the Already undone answer up when the refreshed list moves the row out of view", async () => {
    const rows = Array.from({ length: 8 }, (_, i) =>
      doneItem({ approval_id: `i${i}`, amount: `${i + 1}.0000` }),
    );
    const world = makeWorld({
      done: rows,
      commands: {
        "agent.activity.undo": () => {
          world.done = rows.map((row, i) =>
            i === 1
              ? {
                  ...row,
                  state: "undone" as const,
                  state_words: "Undone",
                  undone: {
                    by: { user_id: ASHA, name: "Asha" },
                    at: hoursFromNow(-0.1),
                    record: { kind: "journal" as const, id: "j2" },
                  },
                  undo: { available: false, reason: "compensated", words: "Already undone" },
                }
              : row,
          );
          return undoResult(true);
        },
      },
    });
    renderHome(world);
    const done = section("Done for you");
    await within(done).findByText("INR 1.0000");
    const second = within(done).getAllByRole("listitem")[1] as HTMLElement;
    await userEvent.click(within(second).getByRole("button", { name: "Undo" }));
    const dialog = await screen.findByRole("dialog", { name: "Undo this change?" });
    await userEvent.click(within(dialog).getByRole("button", { name: "Undo this change" }));

    const already = await screen.findByRole("dialog", { name: "Already undone" });
    await waitFor(() => expect(world.done[1]?.state).toBe("undone"));
    await within(done).findByText(/^Undone by Asha/);
    expect(already).toBeVisible();
    await userEvent.click(within(already).getByRole("button", { name: "Done" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  });

  it("ends in words, with only Close, for every refusal the server makes over HTTP", async () => {
    for (const [reason, words] of [
      ["journal_carries_tax", "This journal carries tax; undo it with Correct."],
      ["document_not_a_draft", "It was issued; use Correct."],
      ["undo_not_available", "Undo is not available for this kind of change; use Correct."],
      ["capability:journal.reverse", "You don’t have permission to undo this."],
    ] as const) {
      const world = makeWorld({
        done: [doneItem()],
        commands: { "agent.activity.undo": () => refusedOverHttp(reason) },
      });
      renderHome(world);
      const dialog = await openUndo();
      await userEvent.click(within(dialog).getByRole("button", { name: "Undo this change" }));
      expect(await within(dialog).findByRole("alert")).toHaveTextContent(words);
      expect(within(dialog).queryByRole("button", { name: "Undo this change" })).toBeNull();
      expect(within(dialog).queryByLabelText("Date of the reversal")).toBeNull();
      await userEvent.click(within(dialog).getByRole("button", { name: "Done" }));
      await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
      cleanup();
      client.clear();
    }
  });

  it("reads a refusal that arrives as a receipt the same way", async () => {
    const world = makeWorld({
      done: [doneItem()],
      commands: { "agent.activity.undo": () => refused("journal_carries_tax") },
    });
    renderHome(world);
    const dialog = await openUndo();
    await userEvent.click(within(dialog).getByRole("button", { name: "Undo this change" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent(
      "This journal carries tax; undo it with Correct.",
    );
  });

  it("asks for no date when it discards a draft, and says so", async () => {
    const world = makeWorld({
      done: [
        doneItem({
          operation: "commercial.document.draft",
          undo: {
            available: true,
            reason: null,
            words: "Undo",
            compensator: "commercial.document.discard",
          },
          record: { kind: "document", id: "h1" },
        }),
      ],
    });
    renderHome(world);
    const dialog = await openUndo();
    expect(within(dialog).getByText("This discards the draft Copilot prepared.")).toBeVisible();
    expect(within(dialog).queryByLabelText("Date of the reversal")).not.toBeInTheDocument();
  });

  it("cannot be dismissed while the command is in flight, and then closes on its answer", async () => {
    let release: () => void = () => undefined;
    const world = makeWorld({
      done: [doneItem()],
      hold: { "agent.activity.undo": new Promise<void>((resolve) => (release = resolve)) },
      commands: { "agent.activity.undo": () => undoResult() },
    });
    renderHome(world);
    const dialog = await openUndo();
    await userEvent.click(within(dialog).getByRole("button", { name: "Undo this change" }));
    expect(await within(dialog).findByRole("button", { name: "Undoing" })).toBeDisabled();
    expect(within(dialog).getByRole("button", { name: "Cancel" })).toBeDisabled();
    await userEvent.keyboard("{Escape}");
    expect(screen.getByRole("dialog", { name: "Undo this change?" })).toBeVisible();
    release();
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  });
});

describe("Coming up", () => {
  it("groups items by day, says Overdue in words, and keeps amounts exact with their currency", async () => {
    renderHome(
      makeWorld({
        coming: [
          comingItem({
            key: "receivable_due:r1",
            kind: "receivable_due",
            id: "r1",
            date: "2026-11-17",
            overdue: true,
            when_words: "Overdue by 3 days",
            title: "Invoice INV-7 to Orbit Traders is overdue",
            why: "Due on 17 Nov and still open.",
            amount: "99999999999999999999.1234",
            currency: "INR",
            open: { href_kind: "invoice", id: "inv-7" },
            record: { kind: "invoice", id: "inv-7" },
          }),
          comingItem(),
          comingItem({
            key: "period_end:fp1",
            kind: "period_end",
            id: "fp1",
            date: "2026-11-30",
            when_words: "In 10 days",
            title: "The 2026-11 period ends",
            why: "It is the open period.",
            amount: null,
            currency: null,
            open: { href_kind: "period_close", id: null },
            record: null,
          }),
        ],
      }),
    );
    const coming = section("Coming up");
    expect(await within(coming).findByText(/Invoice INV-7/)).toBeVisible();
    const headings = within(coming)
      .getAllByRole("heading", { level: 3 })
      .map((h) => h.textContent);
    expect(headings).toEqual(["Overdue", "Sun, Nov 22", "Mon, Nov 30"]);
    expect(within(coming).getByText("Overdue by 3 days")).toBeVisible();
    expect(within(coming).getByText("INR 99999999999999999999.1234")).toBeVisible();
    expect(within(coming).getByText("INR 450.0000")).toBeVisible();
    const links = within(coming).getAllByRole("link", { name: "Open" });
    expect(links.map((a) => a.getAttribute("href"))).toEqual([
      "/app/money/invoices/inv-7",
      "/app/money/bills/bill-9",
      "/app/tools/close",
    ]);
  });

  it("offers Ask Copilot with the record, and hands over a document the books expect", async () => {
    const requests: CopilotRequest[] = [];
    renderHome(
      makeWorld({
        coming: [
          comingItem(),
          comingItem({
            key: "expected_bank_statement:acct-1",
            kind: "expected_bank_statement",
            id: "acct-1",
            date: "2026-11-21",
            when_words: "Expected tomorrow",
            title: "A bank statement for Current account 4411 is expected",
            why: "No statement was imported in the last 35 days.",
            amount: null,
            currency: null,
            open: { href_kind: "bank_account", id: "acct-1" },
            record: null,
            offer: "hand_copilot_document",
          }),
        ],
      }),
      { onRequest: (r) => requests.push(r) },
    );
    const coming = section("Coming up");
    await userEvent.click(await within(coming).findByRole("button", { name: "Ask Copilot" }));
    expect(requests[0]).toEqual({
      record: {
        kind: "bill",
        id: "bill-9",
        label: "Bill VB-9 from Acme Supplies falls due",
      },
    });
    await userEvent.click(
      within(coming).getByRole("button", { name: "Hand Copilot the document" }),
    );
    expect(requests[1]).toEqual({ addMenu: true });
    expect(within(coming).getAllByRole("button", { name: "Ask Copilot" })).toHaveLength(1);
  });
});
