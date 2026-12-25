import AsyncStorage from "@react-native-async-storage/async-storage";

import {
  activeTenantId,
  activeWorkspace,
  clearWorkspace,
  hydrateWorkspace,
  onWorkspaceChange,
  registerRequestController,
  releaseRequestController,
  resolveActiveWorkspace,
  selectWorkspace,
  workspaceEpoch,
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

const payload = (ids: string[]) => ({
  tenant_mappings: ids.map((id) => ({ tenant_id: id, label: `WS ${id}` })),
  active_tenant_context: ids[0],
});

describe("workspace store", () => {
  beforeEach(() => {
    clearWorkspace();
  });

  it("resolves the server active context without a persisted choice", () => {
    resolveActiveWorkspace(payload(["t1", "t2"]));
    expect(activeTenantId()).toBe("t1");
    expect(activeWorkspace()?.label).toBe("WS t1");
  });

  it("switching aborts in-flight controllers and bumps the epoch", () => {
    resolveActiveWorkspace(payload(["t1", "t2"]));
    const controller = new AbortController();
    registerRequestController(controller);
    const epoch = workspaceEpoch();
    const events: boolean[] = [];
    const off = onWorkspaceChange((c) => events.push(c.switched));
    selectWorkspace("t2");
    expect(controller.signal.aborted).toBe(true);
    expect(workspaceEpoch()).toBe(epoch + 1);
    expect(events).toContain(true);
    off();
    releaseRequestController(controller);
  });

  it("same-id select is a no-op", () => {
    resolveActiveWorkspace(payload(["t1", "t2"]));
    const epoch = workspaceEpoch();
    selectWorkspace("t1");
    expect(workspaceEpoch()).toBe(epoch);
  });

  describe("after a cold start", () => {
    const CHOICE_KEY = "ledgermind.active_tenant_id";

    it("sends the restored choice before the membership list is read", async () => {
      await AsyncStorage.setItem(CHOICE_KEY, "t2");
      await hydrateWorkspace();
      expect(activeTenantId()).toBe("t2");
    });

    it("has no workspace when nothing was chosen on this device", async () => {
      await AsyncStorage.removeItem(CHOICE_KEY);
      await hydrateWorkspace();
      expect(activeTenantId()).toBeNull();
    });

    it("keeps the restored choice over the server's default and names it", async () => {
      await AsyncStorage.setItem(CHOICE_KEY, "t2");
      await hydrateWorkspace();
      const epoch = workspaceEpoch();
      const events: boolean[] = [];
      const off = onWorkspaceChange((c) => events.push(c.switched));
      resolveActiveWorkspace(payload(["t1", "t2"]));
      expect(activeTenantId()).toBe("t2");
      expect(activeWorkspace()?.label).toBe("WS t2");
      // Same workspace: screens hear the name, no request is aborted.
      expect(workspaceEpoch()).toBe(epoch);
      expect(events).toEqual([false]);
      off();
    });

    it("replaces a restored choice that is no longer a membership", async () => {
      await AsyncStorage.setItem(CHOICE_KEY, "gone");
      await hydrateWorkspace();
      const controller = new AbortController();
      registerRequestController(controller);
      resolveActiveWorkspace(payload(["t1", "t2"]));
      expect(activeTenantId()).toBe("t1");
      expect(controller.signal.aborted).toBe(true);
      expect(await AsyncStorage.getItem(CHOICE_KEY)).toBe("t1");
      releaseRequestController(controller);
    });
  });

  it("clearing ends the session scope", () => {
    resolveActiveWorkspace(payload(["t1"]));
    const events: { switched: boolean; sessionEnded: boolean }[] = [];
    const off = onWorkspaceChange((c) => events.push(c));
    clearWorkspace();
    expect(activeTenantId()).toBeNull();
    expect(events.at(-1)?.sessionEnded).toBe(true);
    off();
  });
});
