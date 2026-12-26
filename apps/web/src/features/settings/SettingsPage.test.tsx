import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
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
const emailIn = vi.hoisted(() => ({ available: true }));
vi.mock("./InboundEmailPanel", () => ({
  InboundEmailPanel: () => <p>Email-in panel stub</p>,
  useEmailInAvailable: () => emailIn.available,
}));
vi.mock("../ask/AiSettingsPage", () => ({ AiSettingsPage: () => <p>AI settings stub</p> }));
vi.mock("../ask/AiActivityPage", () => ({ AiActivityPage: () => <p>AI activity stub</p> }));
vi.mock("../ai-records/AiRecordsPage", () => ({
  AiRecordsPage: () => <p>AI requests stub</p>,
}));
vi.mock("../automations/AutomationsPage", () => ({
  AutomationsPage: () => <p>Automations stub</p>,
}));
vi.mock("../audit/AuditPage", () => ({ AuditLog: () => <p>Audit log stub</p> }));
vi.mock("../tax/TaxSetupPanel", () => ({ TaxSetupPanel: () => <p>Tax setup stub</p> }));
const theme = vi.hoisted(() => ({ setMode: vi.fn() }));
vi.mock("../../design-system/theme", () => ({
  useTheme: () => ({ mode: "light", setMode: theme.setMode }),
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
function mount(address = "/app/settings") {
  window.history.replaceState({}, "", address);
  render(
    <QueryClientProvider client={client}>
      <SettingsPage />
    </QueryClientProvider>,
  );
}
beforeEach(() => {
  emailIn.available = true;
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

describe("base currency", () => {
  const stored = (base_currency: string) =>
    client.setQueryData(workspaceKeys.preferences("tenant-a"), { ...INITIAL, base_currency });
  const shown = () => {
    const field = screen.getByLabelText<HTMLSelectElement>("Base currency");
    return [field.value, field.selectedOptions[0]?.textContent];
  };

  it("shows an Australian workspace its own currency", () => {
    stored("AUD");
    mount();
    expect(shown()).toEqual(["AUD", "AUD · Australian dollar"]);
  });

  it("shows a currency it has no name for as itself, and keeps it on a save", async () => {
    stored("NZD");
    mount();
    expect(shown()).toEqual(["NZD", "NZD"]);
    fireEvent.change(screen.getByLabelText("Country"), { target: { value: "AU" } });
    fireEvent.click(screen.getByRole("button", { name: "Save preferences" }));
    await waitFor(() =>
      expect(preferences.putPreferences).toHaveBeenCalledWith(
        expect.objectContaining({ base_currency: "NZD", country: "AU" }),
        7,
      ),
    );
  });
});

describe("country", () => {
  it("shows a country it has no name for as itself, not as the first on the list", () => {
    client.setQueryData(workspaceKeys.preferences("tenant-a"), { ...INITIAL, country: "NZ" });
    mount();
    const field = screen.getByLabelText<HTMLSelectElement>("Country");
    expect([field.value, field.selectedOptions[0]?.textContent]).toEqual(["NZ", "NZ"]);
  });
});

it("links to the sender details from Business", () => {
  mount();
  expect(screen.getByRole("link", { name: "Sender details" })).toHaveAttribute(
    "href",
    "/app/settings/sender",
  );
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
    mount("/app/settings?tab=team");
    expect(await screen.findByText("Finance manager")).toBeVisible();
    expect(screen.queryByText("FINANCE_MANAGER")).not.toBeInTheDocument();
    expect(screen.queryByText(/identity provider/i)).not.toBeInTheDocument();
  });

  it("keeps access and people in the Team tab, and Email-in in its own", () => {
    mount("/app/settings?tab=team");
    expect(screen.getByRole("tab", { name: "Team", selected: true })).toBeVisible();
    expect(screen.getByText("Team panel stub")).toBeVisible();
    expect(screen.queryByText("Email-in panel stub")).not.toBeInTheDocument();
    cleanup();
    mount("/app/settings?tab=email");
    expect(screen.getByText("Email-in panel stub")).toBeVisible();
  });

  it("lists the permissions behind the role only when asked", async () => {
    vi.mocked(preferences.getCapabilityScope).mockResolvedValue({
      role: "FINANCE_MANAGER",
      granted_capabilities: ["ledger:read"],
    } as never);
    mount("/app/settings?tab=team");
    await screen.findByText("Finance manager");
    expect(screen.queryByText("ledger:read")).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Permissions" }));
    expect(screen.getByText("ledger:read")).toBeVisible();
  });
});

const tabNames = () => screen.getAllByRole("tab").map((tab) => tab.textContent);

describe("one page, one tab for each area", () => {
  it("offers every area, and leaves out Email-in where it cannot work", () => {
    mount();
    expect(tabNames()).toEqual([
      "Business",
      "Team",
      "Tax",
      "AI",
      "Email-in",
      "Appearance",
      "Audit log",
    ]);
    cleanup();
    emailIn.available = false;
    mount("/app/settings?tab=email");
    expect(tabNames()).not.toContain("Email-in");
    expect(screen.getByRole("tab", { name: "Business", selected: true })).toBeVisible();
  });

  it("puts the tab in the address without adding to Back", async () => {
    mount();
    const before = window.history.length;
    await userEvent.click(screen.getByRole("tab", { name: "Audit log" }));
    expect(window.location.search).toBe("?tab=audit");
    expect(screen.getByText("Audit log stub")).toBeVisible();
    await userEvent.click(screen.getByRole("tab", { name: "Tax" }));
    expect(screen.getByText("Tax setup stub")).toBeVisible();
    expect(window.history.length).toBe(before);
  });

  it("holds AI settings, activity and automations in the AI tab", async () => {
    mount("/app/settings?tab=ai");
    expect(screen.getByText("AI settings stub")).toBeVisible();
    await userEvent.click(screen.getByRole("radio", { name: "Activity" }));
    expect(window.location.search).toBe("?tab=ai&view=activity");
    expect(screen.getByText("AI activity stub")).toBeVisible();
    await userEvent.click(screen.getByRole("radio", { name: "Requests" }));
    expect(window.location.search).toBe("?tab=ai&view=requests");
    expect(screen.getByText("AI requests stub")).toBeVisible();
    await userEvent.click(screen.getByRole("radio", { name: "Automations" }));
    expect(screen.getByText("Automations stub")).toBeVisible();
  });
});

describe("one control for each choice", () => {
  it("picks the business type from a select", async () => {
    mount();
    expect(screen.getByLabelText("Business type")).toHaveValue("service");
    fireEvent.change(screen.getByLabelText("Business type"), { target: { value: "retail" } });
    fireEvent.click(screen.getByRole("button", { name: "Save preferences" }));
    await waitFor(() =>
      expect(preferences.putPreferences).toHaveBeenCalledWith(
        expect.objectContaining({ business_type: "retail" }),
        7,
      ),
    );
  });

  it("switches the theme in the Appearance tab", () => {
    mount("/app/settings?tab=appearance");
    expect(screen.getByRole("combobox", { name: "Appearance" })).toHaveValue("light");
    fireEvent.change(screen.getByRole("combobox", { name: "Appearance" }), {
      target: { value: "dark" },
    });
    expect(theme.setMode).toHaveBeenCalledWith("dark");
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

describe("AI model in the local app", () => {
  // A local run with no provider stops with these words
  // (`NO_PROVIDER_DETAIL_LOCAL` in apps/core/src/copilot/lm.rs). Every label
  // they name must be on this page, in that order, ending at the control that
  // connects a provider.
  const LOCAL_DETAIL =
    "No AI provider is configured. On the computer running LedgerMind, open Settings, then Connections, and choose Connect AI model.";

  const local = (cloud: { connected: boolean; model?: string }, desktop = false) => {
    vi.spyOn(runtimeConfig, "isLocalRuntime").mockReturnValue(true);
    vi.spyOn(runtimeConfig, "runtimeConfig").mockReturnValue({
      apiBaseUrl: "",
      authIssuerUrl: "",
      authClientId: "",
      authAudience: "",
      local: true,
      desktop,
    });
    return vi.spyOn(auth, "localStatus").mockResolvedValue({ cloud });
  };

  it("has every place the no-provider words send a local user to", async () => {
    local({ connected: false });
    mount();
    expect(screen.getByRole("heading", { name: "Settings" })).toBeVisible();
    expect(screen.getByRole("heading", { name: "Connections" })).toBeVisible();
    expect(await screen.findByRole("button", { name: "Connect AI model" })).toBeEnabled();
    const labels = ["Settings", "Connections", "Connect AI model"];
    let from = 0;
    for (const label of labels) {
      const at = LOCAL_DETAIL.indexOf(label, from);
      expect(at, label).toBeGreaterThanOrEqual(from);
      from = at + label.length;
    }
  });

  it("connects the person's own key and forgets it", async () => {
    local({ connected: false });
    const connect = vi.spyOn(auth, "connectModel").mockResolvedValue();
    mount();
    const user = userEvent.setup();
    await user.type(await screen.findByLabelText("Address"), "https://api.example.com/v1");
    await user.type(screen.getByLabelText("Model"), "some-model");
    const key = screen.getByLabelText("API key");
    expect(key).toHaveAttribute("type", "password");
    await user.type(key, "sk-test-key");
    await user.click(screen.getByRole("button", { name: "Connect AI model" }));
    expect(connect).toHaveBeenCalledWith({
      baseUrl: "https://api.example.com/v1",
      model: "some-model",
      key: "sk-test-key",
    });
    await waitFor(() => expect(screen.getByLabelText("API key")).toHaveValue(""));
  });

  it("names the connected model and can disconnect it", async () => {
    local({ connected: true, model: "some-model" });
    const disconnect = vi.spyOn(auth, "disconnectCloud").mockResolvedValue();
    mount();
    expect(await screen.findByText("some-model")).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "Disconnect AI model" }));
    await waitFor(() => expect(disconnect).toHaveBeenCalled());
  });

  it("offers the server connection in the desktop app only", async () => {
    local({ connected: false });
    mount();
    await screen.findByRole("button", { name: "Connect AI model" });
    expect(screen.queryByRole("button", { name: "Use a LedgerMind server" })).toBeNull();
    cleanup();
    vi.restoreAllMocks();
    local({ connected: false }, true);
    mount();
    expect(await screen.findByRole("button", { name: "Use a LedgerMind server" })).toBeVisible();
  });
});
