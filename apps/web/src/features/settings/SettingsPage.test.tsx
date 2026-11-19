import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiError } from "@finops/api-client";
import * as preferences from "../../lib/preferences";
import { workspaceKeys } from "../../lib/query";
import {
  clearWorkspace,
  resolveActiveWorkspace,
  selectWorkspace,
} from "../../lib/active-workspace";
import { SettingsPage } from "./SettingsPage";

vi.mock("./TeamPanel", () => ({
  TeamPanel: () => <p>Team panel stub</p>,
}));
vi.mock("./InboundEmailPanel", () => ({
  InboundEmailPanel: () => <p>Email-in panel stub</p>,
}));
vi.mock("../../design-system/theme", () => ({
  useTheme: () => ({ mode: "light", setMode: () => undefined }),
}));

const INITIAL: preferences.PreferenceView = {
  base_currency: "USD",
  country: "US",
  fiscal_year_start_month: 1,
  business_type: "service",
  version: 7,
  updated_at: "2026-10-26T12:00:00+00:00",
};
const LATEST = { ...INITIAL, country: "AU", version: 8 };
let client: QueryClient;
function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((done) => {
    resolve = done;
  });
  return { promise, resolve };
}
function mount() {
  render(
    <QueryClientProvider client={client}>
      <SettingsPage />
    </QueryClientProvider>,
  );
}
beforeEach(() => {
  localStorage.clear();
  clearWorkspace();
  resolveActiveWorkspace({
    tenant_mappings: [{ tenant_id: "tenant-a" }, { tenant_id: "tenant-b" }],
    active_tenant_context: "tenant-a",
  });
  client = new QueryClient({
    defaultOptions: { queries: { retry: false, gcTime: 0 }, mutations: { retry: false } },
  });
  client.setQueryData(workspaceKeys.preferences("tenant-a"), INITIAL);
  vi.spyOn(preferences, "getPreferences").mockResolvedValue(LATEST);
  vi.spyOn(preferences, "getEntityProfile").mockResolvedValue(null);
  vi.spyOn(preferences, "getCapabilityScope").mockResolvedValue(null);
  vi.spyOn(preferences, "putPreferences").mockResolvedValue({
    ...INITIAL,
    country: "GB",
    version: 8,
  });
});
afterEach(() => {
  cleanup();
  client.clear();
  vi.restoreAllMocks();
  clearWorkspace();
});

describe("preference draft concurrency", () => {
  it("keeps the version the draft started from when background data advances", async () => {
    mount();
    fireEvent.change(screen.getByLabelText("Country"), { target: { value: "GB" } });
    act(() => client.setQueryData(workspaceKeys.preferences("tenant-a"), LATEST));
    expect(screen.getByLabelText("Country")).toHaveValue("GB");
    fireEvent.click(screen.getByRole("button", { name: "Save preferences" }));
    await waitFor(() =>
      expect(preferences.putPreferences).toHaveBeenCalledWith(
        expect.objectContaining({ country: "GB" }),
        7,
      ),
    );
  });

  it("keeps conflicted fields locked until Reload latest finishes", async () => {
    vi.mocked(preferences.putPreferences).mockRejectedValueOnce(
      new ApiError(409, "conflict", "stale version"),
    );
    const reload = deferred<preferences.PreferenceView>();
    vi.mocked(preferences.getPreferences).mockReturnValue(reload.promise);
    mount();
    fireEvent.change(screen.getByLabelText("Country"), { target: { value: "GB" } });
    fireEvent.click(screen.getByRole("button", { name: "Save preferences" }));
    await screen.findByText("Preferences changed elsewhere");
    fireEvent.click(screen.getByRole("button", { name: "Reload latest preferences" }));
    expect(screen.getByLabelText("Country")).toBeDisabled();
    expect(screen.getByLabelText("Country")).toHaveValue("GB");
    await act(async () => reload.resolve(LATEST));
    await waitFor(() => expect(screen.getByLabelText("Country")).toBeEnabled());
    expect(screen.getByLabelText("Country")).toHaveValue("AU");
    expect(screen.queryByText("Preferences changed elsewhere")).not.toBeInTheDocument();
    fireEvent.change(screen.getByLabelText("Country"), { target: { value: "SG" } });
    fireEvent.click(screen.getByRole("button", { name: "Save preferences" }));
    await waitFor(() =>
      expect(preferences.putPreferences).toHaveBeenLastCalledWith(
        expect.objectContaining({ country: "SG" }),
        8,
      ),
    );
  });

  it("retains the conflicted draft and guard when reloading fails", async () => {
    vi.mocked(preferences.putPreferences).mockRejectedValue(
      new ApiError(409, "conflict", "stale version"),
    );
    vi.mocked(preferences.getPreferences).mockRejectedValue(new Error("Connection unavailable"));
    mount();
    fireEvent.change(screen.getByLabelText("Country"), { target: { value: "GB" } });
    fireEvent.click(screen.getByRole("button", { name: "Save preferences" }));
    fireEvent.click(await screen.findByRole("button", { name: "Reload latest preferences" }));
    await screen.findByText("Couldn't reload preferences");
    expect(screen.getByLabelText("Country")).toHaveValue("GB");
    expect(screen.getByLabelText("Country")).toBeDisabled();
    expect(screen.getByRole("button", { name: "Save preferences" })).toBeDisabled();
    vi.mocked(preferences.getPreferences).mockResolvedValue(LATEST);
    fireEvent.click(screen.getByRole("button", { name: "Reload latest preferences" }));
    await waitFor(() => expect(screen.getByLabelText("Country")).toHaveValue("AU"));
  });

  it("drops the previous workspace's unsaved draft on a workspace switch", async () => {
    client.setQueryData(workspaceKeys.preferences("tenant-b"), {
      ...INITIAL,
      country: "SG",
      version: 2,
    });
    mount();
    fireEvent.change(screen.getByLabelText("Country"), { target: { value: "GB" } });
    act(() => selectWorkspace("tenant-b"));
    await waitFor(() => expect(screen.getByLabelText("Country")).toHaveValue("SG"));
    expect(screen.queryByRole("button", { name: "Save preferences" })).not.toBeInTheDocument();
    expect(preferences.putPreferences).not.toHaveBeenCalled();
  });
});

describe("access and team", () => {
  it("names the role in words and points owners to the Team section", async () => {
    vi.mocked(preferences.getCapabilityScope).mockResolvedValue({
      role: "FINANCE_MANAGER",
      granted_capabilities: ["ledger:read"],
    } as never);
    mount();
    expect(await screen.findByText("Finance manager")).toBeVisible();
    expect(screen.queryByText("FINANCE_MANAGER")).not.toBeInTheDocument();
    expect(screen.queryByText(/identity provider/i)).not.toBeInTheDocument();
    expect(
      screen.getByText("Workspace owners change roles and invite people in Team below."),
    ).toBeVisible();
  });

  it("renders the Team section with its navigation link", () => {
    mount();
    expect(screen.getByRole("link", { name: /Team/ })).toHaveAttribute("href", "#workspace-team");
    expect(screen.getByRole("heading", { name: "Team" })).toBeVisible();
    expect(screen.getByText("Team panel stub")).toBeVisible();
  });
});
