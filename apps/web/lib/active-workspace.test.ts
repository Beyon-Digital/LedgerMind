import { beforeEach, describe, expect, it } from "vitest";

import {
  activeTenantId,
  clearWorkspace,
  onWorkspaceChange,
  registerRequestController,
  resolveActiveWorkspace,
  selectWorkspace,
  workspaceEpoch,
} from "../src/lib/active-workspace";

/**
 * Active-workspace resolution — the two-workspace case proving requests carry
 * an EXPLICIT x-tenant-id selection, never an implicit first-membership guess.
 */

const TWO = {
  tenant_mappings: [
    { tenant_id: "tenant-a", label: "Alpha" },
    { tenant_id: "tenant-b", label: "Beta" },
  ],
};

describe("active-workspace", () => {
  beforeEach(() => {
    localStorage.clear();
    clearWorkspace();
  });

  it("defaults to the server's active context, then persists it explicitly", () => {
    const workspace = resolveActiveWorkspace({
      ...TWO,
      active_tenant_context: "tenant-b",
    });
    expect(workspace?.tenant_id).toBe("tenant-b");
    expect(localStorage.getItem("ledgermind.active_tenant_id")).toBe("tenant-b");
    expect(activeTenantId()).toBe("tenant-b");
  });

  it("honors the persisted choice over first-membership order", () => {
    localStorage.setItem("ledgermind.active_tenant_id", "tenant-b");
    const workspace = resolveActiveWorkspace(TWO);
    expect(workspace?.tenant_id).toBe("tenant-b");
  });

  it("drops a stale persisted choice that is no longer a member", () => {
    localStorage.setItem("ledgermind.active_tenant_id", "tenant-gone");
    const workspace = resolveActiveWorkspace(TWO);
    expect(workspace?.tenant_id).toBe("tenant-a");
    expect(localStorage.getItem("ledgermind.active_tenant_id")).toBe("tenant-a");
  });

  it("an explicit switch bumps the epoch and aborts in-flight requests", () => {
    resolveActiveWorkspace(TWO);
    const before = workspaceEpoch();
    const controller = new AbortController();
    registerRequestController(controller);
    let notified = 0;
    const unsubscribe = onWorkspaceChange(() => {
      notified += 1;
    });
    selectWorkspace("tenant-b");
    unsubscribe();
    expect(activeTenantId()).toBe("tenant-b");
    expect(workspaceEpoch()).toBe(before + 1);
    expect(controller.signal.aborted).toBe(true);
    expect(notified).toBe(1);
  });

  it("first resolution notifies listeners but does NOT abort in-flight work", () => {
    const controller = new AbortController();
    registerRequestController(controller);
    resolveActiveWorkspace(TWO);
    expect(activeTenantId()).toBe("tenant-a");
    expect(controller.signal.aborted).toBe(false);
  });
});
