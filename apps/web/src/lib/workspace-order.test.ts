import { beforeEach, describe, expect, it } from "vitest";

import {
  forgetWorkspaceOrder,
  orderWorkspaces,
  pinnedWorkspaces,
  recentWorkspaces,
  recordOpened,
  togglePinned,
} from "./workspace-order";

const mapping = (tenant_id: string, label: string) => ({ tenant_id, label });
const ALL = [
  mapping("z", "Zinc Traders"),
  mapping("a", "Aster Studio"),
  mapping("m", "Maple & Sons LLP"),
  mapping("b", "Birch Books"),
];
const ids = (list: { tenant_id: string }[]) => list.map((m) => m.tenant_id);

beforeEach(() => {
  localStorage.clear();
});

describe("ordering workspaces", () => {
  it("lists by name when nothing is pinned or recent", () => {
    expect(ids(orderWorkspaces(ALL))).toEqual(["a", "b", "m", "z"]);
  });

  it("puts pinned first, then recently opened, then the rest by name", () => {
    const ordered = orderWorkspaces(ALL, { pinned: ["z"], recent: ["m", "z"] });
    expect(ids(ordered)).toEqual(["z", "m", "a", "b"]);
  });

  it("keeps pins in the order they were pinned and recents newest first", () => {
    const ordered = orderWorkspaces(ALL, { pinned: ["m", "a"], recent: ["z", "b"] });
    expect(ids(ordered)).toEqual(["m", "a", "z", "b"]);
  });

  it("searches every word, in any order and case, without reordering", () => {
    expect(ids(orderWorkspaces(ALL, { query: "  sons MAPLE " }))).toEqual(["m"]);
    expect(ids(orderWorkspaces(ALL, { query: "b", pinned: ["b"] }))).toEqual(["b"]);
    expect(orderWorkspaces(ALL, { query: "nothing like this" })).toEqual([]);
  });

  it("ignores a pinned or recent id that is no longer a membership", () => {
    expect(ids(orderWorkspaces(ALL, { pinned: ["gone"], recent: ["gone"] }))).toEqual([
      "a",
      "b",
      "m",
      "z",
    ]);
  });
});

describe("what this device remembers", () => {
  it("pins and unpins", () => {
    expect(togglePinned("a")).toEqual(["a"]);
    expect(togglePinned("b")).toEqual(["a", "b"]);
    expect(togglePinned("a")).toEqual(["b"]);
    expect(pinnedWorkspaces()).toEqual(["b"]);
  });

  it("keeps the eight most recently opened, newest first, once each", () => {
    for (const id of ["1", "2", "3", "4", "5", "6", "7", "8", "9", "2"]) recordOpened(id);
    expect(recentWorkspaces()).toEqual(["2", "9", "8", "7", "6", "5", "4", "3"]);
  });

  it("forgets both on sign-out and survives unreadable storage", () => {
    togglePinned("a");
    recordOpened("a");
    forgetWorkspaceOrder();
    expect(pinnedWorkspaces()).toEqual([]);
    expect(recentWorkspaces()).toEqual([]);
    localStorage.setItem("ledgermind.workspaces.pinned", "{not json");
    expect(pinnedWorkspaces()).toEqual([]);
  });
});
