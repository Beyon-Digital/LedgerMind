import { beforeEach, describe, expect, it } from "vitest";

import {
  activeTenantId,
  activeWorkspace,
  clearWorkspace,
  hydrateWorkspace,
  onWorkspaceChange,
  registerRequestController,
  releaseRequestController,
  resolveActiveWorkspace,
  workspaceEpoch,
} from "./active-workspace";

const CHOICE_KEY = "ledgermind.active_tenant_id";
const TWO = {
  tenant_mappings: [
    { tenant_id: "t1", label: "Oldest books" },
    { tenant_id: "t2", label: "Chosen books" },
  ],
  active_tenant_context: "t1",
};

beforeEach(() => {
  clearWorkspace();
  localStorage.clear();
});

describe("after a page load", () => {
  it("names the stored choice before the membership list is read", () => {
    localStorage.setItem(CHOICE_KEY, "t2");
    hydrateWorkspace();
    expect(activeTenantId()).toBe("t2");
  });

  it("has no workspace when nothing was chosen in this browser", () => {
    hydrateWorkspace();
    expect(activeTenantId()).toBeNull();
  });

  it("keeps the stored choice over the server's default and names it", () => {
    localStorage.setItem(CHOICE_KEY, "t2");
    hydrateWorkspace();
    const epoch = workspaceEpoch();
    const events: boolean[] = [];
    const off = onWorkspaceChange((change) => events.push(change.switched));
    resolveActiveWorkspace(TWO);
    expect(activeTenantId()).toBe("t2");
    expect(activeWorkspace()?.label).toBe("Chosen books");
    // Same workspace: screens hear the name, no request is aborted.
    expect(workspaceEpoch()).toBe(epoch);
    expect(events).toEqual([false]);
    off();
  });

  it("replaces a stored choice that is no longer a membership", () => {
    localStorage.setItem(CHOICE_KEY, "gone");
    hydrateWorkspace();
    const controller = new AbortController();
    registerRequestController(controller);
    resolveActiveWorkspace(TWO);
    expect(activeTenantId()).toBe("t1");
    expect(controller.signal.aborted).toBe(true);
    expect(localStorage.getItem(CHOICE_KEY)).toBe("t1");
    releaseRequestController(controller);
  });

  it("does not replace a workspace that is already active", () => {
    resolveActiveWorkspace(TWO);
    localStorage.setItem(CHOICE_KEY, "t2");
    hydrateWorkspace();
    expect(activeTenantId()).toBe("t1");
  });
});
