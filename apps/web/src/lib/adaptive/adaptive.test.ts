import { afterEach, describe, expect, it } from "vitest";
import { QueryClient } from "@tanstack/react-query";

import { rankPrompts } from "../../features/ask/prompts";
import { ACTIONS, HAND_DOCUMENT } from "./actions";
import { factsFrom, rowsOf } from "./facts";
import { bindAdaptiveLearning } from "./observe";
import { habitScore, MAX_SHOWN, rank, SHOW_AT, type RankInput } from "./rank";
import { screenKey, SCREENS } from "./screens";
import { forgetEverything, readMemory, recordFacts, recordVisit, type Visit } from "./store";

const DAY = 24 * 60 * 60 * 1000;
const NOW = new Date(2026, 11, 1, 10).getTime();

afterEach(() => forgetEverything());

const input = (over: Partial<RankInput> = {}): RankInput => ({
  actions: ACTIONS,
  screen: "/app/home",
  area: null,
  owned: [],
  facts: {},
  visits: [],
  denied: new Set(),
  now: NOW,
  ...over,
});
const shown = (over: Partial<RankInput> = {}) => rank(input(over)).shown.map((s) => s.action.id);
const visits = (to: string, daysAgo: number[], from = "/app/home"): Visit[] =>
  daysAgo.map((days) => ({ to, from, at: NOW - days * DAY }));

describe("suggested actions", () => {
  it("suggests nothing when the data and habits give no reason to", () => {
    expect(shown()).toEqual([]);
  });

  it("follows the data, most pressing first, and shows at most four", () => {
    expect(shown({ facts: { needsYou: 3 } })).toEqual(["review-needs"]);
    const facts = { needsYou: 3, overdueReceivables: 2, billsToReview: 1, expectedStatements: 1 };
    expect(shown({ facts })).toEqual([
      "review-needs",
      "overdue",
      "review-bills",
      "import-statement",
    ]);
    // Anything past the fourth waits under "More", still ranked.
    const crowded = rank(input({ facts: { ...facts, postings: 0, documents: 0, customers: 0 } }));
    expect(crowded.shown).toHaveLength(MAX_SHOWN);
    expect(crowded.more.length).toBeGreaterThan(0);
  });

  it("offers a first step to an empty workspace", () => {
    const first = shown({ facts: { postings: 0, documents: 0, customers: 0 } });
    expect(first).toContain("hand-document");
    expect(first).toContain("add-customer");
    // An invoice needs a customer first.
    expect(first).not.toContain("new-invoice");
  });

  it("learns what the person tends to do and from where", () => {
    expect(shown({ visits: visits("/app/tools/reports", [1, 2, 3]) })).toEqual(["reports"]);
    // One old visit is not a habit.
    expect(shown({ visits: visits("/app/tools/reports", [60]) })).toEqual([]);
    expect(habitScore(visits("/x", [1], "/app/money"), "/x", "/app/money", NOW)).toBeGreaterThan(
      habitScore(visits("/x", [1], "/app/tax"), "/x", "/app/money", NOW),
    );
  });

  it("notices a day of the month the person comes back to", () => {
    const monthly = visits("/x", [30, 61]);
    const scattered = visits("/x", [40, 51]);
    expect(habitScore(monthly, "/x", "/y", NOW)).toBeGreaterThan(
      habitScore(scattered, "/x", "/y", NOW),
    );
  });

  it("remembers the hand-off to Copilot like a destination", () => {
    expect(shown({ visits: visits(HAND_DOCUMENT, [1, 2, 3]) })).toEqual(["hand-document"]);
  });

  it("never offers what the page already has, where it is, or what is not allowed", () => {
    const facts = { expectedStatements: 1, needsYou: 2 };
    expect(shown({ facts, screen: "/app/tasks", owned: ["review-needs"] })).not.toContain(
      "review-needs",
    );
    expect(shown({ facts, denied: new Set(["banking.import.stage"]) })).not.toContain(
      "import-statement",
    );
    const onTasks = rank(input({ facts, screen: "/app/tasks" }));
    expect([...onTasks.shown, ...onTasks.more].map((s) => s.action.href)).not.toContain(
      "/app/tasks",
    );
  });

  it("keeps to the screen's own area", () => {
    const tax = rank(input({ screen: "/app/tools/tax", area: "tax", facts: { needsYou: 4 } }));
    expect([...tax.shown, ...tax.more].every((s) => s.action.areas.includes("tax"))).toBe(true);
  });

  it("only opens screens: no suggestion carries anything but a destination", () => {
    for (const action of ACTIONS) {
      if (action.href) expect(action.href).toMatch(/^\/app\/[a-z/-]+$/);
      else expect(action.id).toBe("hand-document");
    }
    expect(SHOW_AT).toBeGreaterThan(0);
  });

  it("suggests on hubs and never on a form, a review or a record", () => {
    for (const path of [
      "/app/money/invoices/new",
      "/app/money/payments/approve",
      "/app/money/payments/release",
      "/app/money/bills/abc-1",
      "/app/ask",
    ]) {
      expect(SCREENS[path]).toBeUndefined();
    }
  });
});

describe("learning from loaded data", () => {
  it("reads lists in the shapes the screens load", () => {
    expect(rowsOf([{ a: 1 }])).toHaveLength(1);
    expect(rowsOf({ pages: [{ items: [{}] }, { objects: [{}, {}] }] })).toHaveLength(3);
    expect(rowsOf({ total: 3 })).toBeNull();
    expect(factsFrom(["money-out", "bills", "posted"], { items: [] })).toBeNull();
    expect(
      factsFrom(["coming-up"], {
        items: [
          { kind: "receivable_due", overdue: true },
          { kind: "receivable_due", overdue: false },
        ],
      }),
    ).toMatchObject({ overdueReceivables: 1, billsDue: 0 });
  });

  it("stores counts from successful reads and nothing else", async () => {
    const client = new QueryClient();
    const stop = bindAdaptiveLearning(client);
    await client.fetchQuery({
      queryKey: ["lm", "t1", "overview"],
      queryFn: () => ({
        // Accounts, not open invoices: an empty ledger still has these.
        receivable_count: 1,
        payable_count: 2,
        receivables: "125.0000",
        payables: "0.0000",
        total_assets: "900.0000",
        activity: [{ description: "Paid Asha" }],
      }),
    });
    expect(readMemory("t1").facts).toEqual({ receivables: 1, payables: 0, postings: 1 });
    expect(window.localStorage.getItem("lm.adaptive.v1:t1")).not.toMatch(/Asha|900|125/);
    expect(readMemory("t2").facts).toEqual({});
    stop();
  });

  it("removes record ids from what it remembers and forgets at sign-out", () => {
    expect(screenKey("/app/money/bills/0d9f1c2a-77aa")).toBe("/app/money/bills/:id");
    recordVisit("t1", "/app/home", "", NOW);
    recordFacts("t1", { needsYou: 1 });
    forgetEverything();
    expect(readMemory("t1")).toEqual({ visits: [], facts: {} });
    expect(window.localStorage.getItem("lm.adaptive.v1:t1")).toBeNull();
  });

  it("starts afresh from storage it cannot understand", () => {
    window.localStorage.setItem("lm.adaptive.v1:t3", "not json");
    expect(readMemory("t3")).toEqual({ visits: [], facts: {} });
  });
});

describe("suggested prompts", () => {
  const ids = (...args: Parameters<typeof rankPrompts>) => rankPrompts(...args).map((p) => p.id);

  it("starts with general prompts and changes with the books", () => {
    expect(ids({}, [], NOW)).toEqual(["attention", "owed", "spending", "tax"]);
    const empty = ids({ postings: 0, receivables: 0 }, [], NOW);
    expect(empty[0]).toBe("start");
    expect(empty).not.toContain("owed");
    expect(empty).not.toContain("spending");
    expect(ids({ billsDue: 2 }, [], NOW)[0]).toBe("bills");
  });

  it("moves a prompt the person keeps choosing to the front", () => {
    expect(ids({}, visits("prompt:tax", [1, 2], "/app/ask"), NOW)[0]).toBe("tax");
  });
});
