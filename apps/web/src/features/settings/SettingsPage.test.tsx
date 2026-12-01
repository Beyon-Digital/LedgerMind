import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiError } from "@finops/api-client";
import * as auth from "../../lib/auth";
import * as preferences from "../../lib/preferences";
import * as runtimeConfig from "../../lib/runtime-config";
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
  EmailInSection: () => <p>Email-in section stub</p>,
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
  it("names the role in words", async () => {
    vi.mocked(preferences.getCapabilityScope).mockResolvedValue({
      role: "FINANCE_MANAGER",
      granted_capabilities: ["ledger:read"],
    } as never);
    mount();
    expect(await screen.findByText("Finance manager")).toBeVisible();
    expect(screen.queryByText("FINANCE_MANAGER")).not.toBeInTheDocument();
    expect(screen.queryByText(/identity provider/i)).not.toBeInTheDocument();
  });

  it("keeps access, people and email-in under one Team heading", () => {
    mount();
    expect(screen.getByRole("heading", { name: "Team" })).toBeVisible();
    expect(screen.getByText("Team panel stub")).toBeVisible();
    expect(screen.getByText("Email-in section stub")).toBeVisible();
    for (const retired of ["Access", "People", "Invite links", "Preferences", "Appearance"]) {
      expect(screen.queryByRole("heading", { name: retired })).not.toBeInTheDocument();
    }
    expect(screen.queryByRole("navigation", { name: "Settings sections" })).not.toBeInTheDocument();
  });

  it("lists the permissions behind the role only when asked", async () => {
    vi.mocked(preferences.getCapabilityScope).mockResolvedValue({
      role: "FINANCE_MANAGER",
      granted_capabilities: ["ledger:read"],
    } as never);
    mount();
    await screen.findByText("Finance manager");
    expect(screen.queryByText("ledger:read")).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Permissions" }));
    expect(screen.getByText("ledger:read")).toBeVisible();
  });
});

describe("one control for each choice", () => {
  it("picks the business type and the appearance from selects, not tab strips", async () => {
    mount();
    expect(screen.getByLabelText("Business type")).toHaveValue("service");
    expect(screen.getByLabelText("Appearance")).toHaveValue("light");
    expect(screen.queryByRole("tab")).not.toBeInTheDocument();
    fireEvent.change(screen.getByLabelText("Business type"), { target: { value: "retail" } });
    fireEvent.click(screen.getByRole("button", { name: "Save preferences" }));
    await waitFor(() =>
      expect(preferences.putPreferences).toHaveBeenCalledWith(
        expect.objectContaining({ business_type: "retail" }),
        7,
      ),
    );
  });

  it("shows the company name first and the rest of the profile on request", async () => {
    vi.mocked(preferences.getEntityProfile).mockResolvedValue({
      display_name: "Acme Traders",
      legal_name: "Acme Traders Pvt Ltd",
      functional_currency: "INR",
      accounting_timezone: "Asia/Kolkata",
      country_pack_version: "in-2026",
    } as never);
    mount();
    expect(await screen.findByText("Acme Traders")).toBeVisible();
    expect(screen.getByText("Acme Traders Pvt Ltd")).toBeVisible();
    expect(screen.queryByText("Asia/Kolkata")).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Company details" }));
    expect(screen.getByText("Asia/Kolkata")).toBeVisible();
  });
});

describe("cloud AI connection in the local app", () => {
  // A local run with no provider stops with these words
  // (`NO_PROVIDER_DETAIL_LOCAL` in apps/core/src/copilot/lm.rs). Every label
  // they name must be on this page, in that order, ending at the control that
  // connects a provider.
  const LOCAL_DETAIL =
    "No AI provider is configured. On the computer running LedgerMind, open Workspace settings, then Connections, and choose Connect cloud AI.";

  it("has every place the no-provider words send a local user to", async () => {
    vi.spyOn(runtimeConfig, "isLocalRuntime").mockReturnValue(true);
    vi.spyOn(auth, "authConfigured").mockReturnValue(true);
    vi.spyOn(auth, "localStatus").mockResolvedValue({ cloud: { connected: false } });
    mount();
    expect(screen.getByRole("heading", { name: "Workspace settings" })).toBeVisible();
    expect(screen.getByRole("heading", { name: "Connections" })).toBeVisible();
    const connect = await screen.findByRole("button", { name: "Connect cloud AI" });
    expect(connect).toBeEnabled();
    const labels = ["Workspace settings", "Connections", "Connect cloud AI"];
    let from = 0;
    for (const label of labels) {
      const at = LOCAL_DETAIL.indexOf(label, from);
      expect(at, label).toBeGreaterThanOrEqual(from);
      from = at + label.length;
    }
  });
});
