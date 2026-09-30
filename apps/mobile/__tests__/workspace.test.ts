import {
  activeTenantId,
  activeWorkspace,
  clearWorkspace,
  onWorkspaceChange,
  registerRequestController,
  releaseRequestController,
  resolveActiveWorkspace,
  selectWorkspace,
  workspaceEpoch,
} from "../src/lib/workspace";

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
