import AsyncStorage from "@react-native-async-storage/async-storage";

import {
  SEARCH_FROM,
  forgetWorkspaceOrder,
  orderWorkspaces,
  readWorkspaceOrder,
  recordOpened,
  togglePinned,
} from "../src/lib/workspace-order";
import {
  clearWorkspace,
  resolveActiveWorkspace,
  selectWorkspace,
} from "../src/lib/workspace";

jest.mock("@react-native-async-storage/async-storage", () => {
  const store = new Map<string, string>();
  return {
    getItem: jest.fn(async (key: string) => store.get(key) ?? null),
    setItem: jest.fn(async (key: string, value: string) => {
      store.set(key, value);
    }),
    removeItem: jest.fn(async (key: string) => {
      store.delete(key);
    }),
  };
});

const named = (names: Record<string, string>) =>
  Object.entries(names).map(([tenant_id, label]) => ({ tenant_id, label }));

const BOOKS = named({
  a: "Zenith Traders",
  b: "Arora Foods",
  c: "Mehta Steel",
  d: "Blue Kite Studio",
});

beforeEach(async () => {
  await forgetWorkspaceOrder();
});

describe("which workspaces come first", () => {
  it("lists by name when nothing is pinned or recent", () => {
    expect(orderWorkspaces(BOOKS).map((m) => m.tenant_id)).toEqual([
      "b",
      "d",
      "c",
      "a",
    ]);
  });

  it("puts pinned first in pin order, then recent newest first, then by name", () => {
    expect(
      orderWorkspaces(BOOKS, { pinned: ["a", "c"], recent: ["d", "a"] }).map(
        (m) => m.tenant_id,
      ),
    ).toEqual(["a", "c", "d", "b"]);
  });

  it("narrows by every word of the search, in any order or case, and keeps the order", () => {
    expect(
      orderWorkspaces(BOOKS, { query: "  STUDIO blue ", pinned: ["a"] }).map(
        (m) => m.tenant_id,
      ),
    ).toEqual(["d"]);
    expect(orderWorkspaces(BOOKS, { query: "zzz" })).toEqual([]);
  });

  it("offers search from seven workspaces", () => {
    expect(SEARCH_FROM).toBe(7);
  });
});

describe("what this device remembers", () => {
  it("pins and unpins, newest pin last", async () => {
    expect(await togglePinned("a")).toEqual(["a"]);
    expect(await togglePinned("b")).toEqual(["a", "b"]);
    expect(await togglePinned("a")).toEqual(["b"]);
    expect((await readWorkspaceOrder()).pinned).toEqual(["b"]);
  });

  it("keeps the eight most recently opened, newest first, once each", async () => {
    for (const id of ["1", "2", "3", "4", "5", "6", "7", "8", "9", "2"])
      await recordOpened(id);
    expect((await readWorkspaceOrder()).recent).toEqual([
      "2",
      "9",
      "8",
      "7",
      "6",
      "5",
      "4",
      "3",
    ]);
  });

  it("reads nothing from storage that is not a list of ids", async () => {
    await AsyncStorage.setItem("ledgermind.workspaces.pinned", "{oops");
    await AsyncStorage.setItem(
      "ledgermind.workspaces.recent",
      JSON.stringify(["a", 4, null, "b"]),
    );
    expect(await readWorkspaceOrder()).toEqual({
      pinned: [],
      recent: ["a", "b"],
    });
  });

  it("counts a switch as opened", async () => {
    resolveActiveWorkspace({
      tenant_mappings: named({ t1: "One", t2: "Two" }),
      active_tenant_context: "t1",
    });
    selectWorkspace("t2");
    await new Promise((done) => setTimeout(done, 0));
    expect((await readWorkspaceOrder()).recent).toEqual(["t2"]);
  });

  it("forgets pins and recents at sign-out", async () => {
    await togglePinned("a");
    await recordOpened("b");
    clearWorkspace();
    await new Promise((done) => setTimeout(done, 0));
    expect(await readWorkspaceOrder()).toEqual({ pinned: [], recent: [] });
    expect(
      await AsyncStorage.getItem("ledgermind.workspaces.pinned"),
    ).toBeNull();
    expect(
      await AsyncStorage.getItem("ledgermind.workspaces.recent"),
    ).toBeNull();
  });
});
