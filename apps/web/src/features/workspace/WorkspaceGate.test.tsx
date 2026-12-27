import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { accountingApi } from "../../lib/accounting-api";
import {
  activeTenantId,
  clearWorkspace,
  hydrateWorkspace,
  resolveActiveWorkspace,
} from "../../lib/active-workspace";
import { getEntityProfile } from "../../lib/preferences";
import { WorkspaceGate } from "./WorkspaceGate";

vi.mock("../../lib/preferences", () => ({
  getEntityProfile: vi.fn(async () => ({ accounting_timezone: "Asia/Kolkata" })),
}));

const TWO = {
  tenant_mappings: [
    { tenant_id: "t1", label: "Oldest books" },
    { tenant_id: "t2", label: "Chosen books" },
  ],
  active_tenant_context: "t1",
};

/** What the web adapter does: resolve the workspace as the list arrives. */
function answer(payload: typeof TWO | { tenant_mappings: [] }) {
  return { ...payload, workspace: resolveActiveWorkspace(payload) };
}

function mount() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={client}>
      <WorkspaceGate>
        <p>The books</p>
      </WorkspaceGate>
    </QueryClientProvider>,
  );
}

beforeEach(() => {
  clearWorkspace();
  localStorage.clear();
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("the signed-in app waits for its workspace", () => {
  it("reads the workspace's profile, which names its time zone, once it is known", async () => {
    vi.mocked(getEntityProfile).mockClear();
    let settle: () => void = () => undefined;
    vi.spyOn(accountingApi, "tenants").mockImplementation(
      () =>
        new Promise((resolve) => {
          settle = () => resolve(answer(TWO) as never);
        }),
    );
    mount();
    expect(getEntityProfile).not.toHaveBeenCalled();
    settle();
    await screen.findByText("The books");
    await waitFor(() => expect(getEntityProfile).toHaveBeenCalledTimes(1));
  });

  it("shows nothing inside it until the membership list names one", async () => {
    let settle: () => void = () => undefined;
    vi.spyOn(accountingApi, "tenants").mockImplementation(
      () =>
        new Promise((resolve) => {
          settle = () => resolve(answer(TWO) as never);
        }),
    );
    mount();
    expect(screen.queryByText("The books")).toBeNull();
    expect(activeTenantId()).toBeNull();

    settle();
    expect(await screen.findByText("The books")).toBeTruthy();
    expect(activeTenantId()).toBe("t1");
  });

  it("opens at once on the choice stored in this browser and keeps it", async () => {
    localStorage.setItem("ledgermind.active_tenant_id", "t2");
    hydrateWorkspace();
    const tenants = vi
      .spyOn(accountingApi, "tenants")
      .mockImplementation(async () => answer(TWO) as never);
    mount();
    expect(screen.getByText("The books")).toBeTruthy();
    expect(activeTenantId()).toBe("t2");
    await waitFor(() => expect(tenants).toHaveBeenCalled());
    expect(activeTenantId()).toBe("t2");
  });

  it("lets a person with no workspace through to make one", async () => {
    vi.spyOn(accountingApi, "tenants").mockImplementation(
      async () => answer({ tenant_mappings: [] }) as never,
    );
    mount();
    expect(await screen.findByText("The books")).toBeTruthy();
    expect(activeTenantId()).toBeNull();
  });

  it("offers a retry when the list cannot be read and nothing was stored", async () => {
    const tenants = vi
      .spyOn(accountingApi, "tenants")
      .mockRejectedValueOnce(new Error("Failed to fetch"));
    mount();
    expect(await screen.findByText("Your workspace could not open.")).toBeTruthy();
    expect(screen.queryByText("The books")).toBeNull();

    tenants.mockImplementation(async () => answer(TWO) as never);
    await userEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByText("The books")).toBeTruthy();
  });
});
