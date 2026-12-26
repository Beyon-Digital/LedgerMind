import { beforeEach, describe, expect, it } from "vitest";

import { clearWorkspace } from "./active-workspace";
import { readList, writeList, type SavedView } from "./list-views";

const VIEW: SavedView = {
  name: "Overdue",
  filters: { status: "OVERDUE" },
  sort: { column: "amount", direction: "descending" },
  hidden: ["number"],
};

beforeEach(() => localStorage.clear());

describe("what a list remembers", () => {
  it("keeps each workspace's and each list's choices apart", () => {
    writeList("t1", "bills", { hidden: ["due"], views: [VIEW] });
    writeList("t1", "invoices", { hidden: [], views: [] });
    expect(readList("t1", "bills")).toEqual({ hidden: ["due"], views: [VIEW] });
    expect(readList("t1", "invoices")).toEqual({ hidden: [], views: [] });
    expect(readList("t2", "bills")).toEqual({ hidden: null, views: [] });
  });

  it("goes with the session: sign-out removes every workspace's, and nothing else", () => {
    writeList("t1", "bills", { hidden: null, views: [VIEW] });
    writeList("t2", "bills", { hidden: null, views: [VIEW] });
    localStorage.setItem("ledgermind.theme", "dark");
    clearWorkspace();
    expect(readList("t1", "bills").views).toEqual([]);
    expect(readList("t2", "bills").views).toEqual([]);
    expect(localStorage.getItem("ledgermind.theme")).toBe("dark");
  });

  it("starts fresh from storage it cannot read, and drops a view it cannot trust", () => {
    localStorage.setItem("ledgermind.lists.t1", "{not json");
    expect(readList("t1", "bills")).toEqual({ hidden: null, views: [] });
    localStorage.setItem(
      "ledgermind.lists.t1",
      JSON.stringify({ bills: { hidden: ["a", 4], views: [VIEW, { name: 3 }, null] } }),
    );
    expect(readList("t1", "bills")).toEqual({ hidden: ["a"], views: [VIEW] });
  });
});
