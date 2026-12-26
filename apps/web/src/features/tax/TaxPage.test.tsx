import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { taxV2Api, type ExecutionResult, type TaxProfile } from "@finops/api-client";
import * as preferences from "../../lib/preferences";
import * as workbench from "../../lib/workbench";
import {
  clearWorkspace,
  resolveActiveWorkspace,
  selectWorkspace,
} from "../../lib/active-workspace";
import { TaxPage } from "./TaxPage";
import { taxTabs } from "./tax-model";
import {
  blankRule,
  customRuleProblem,
  normalizeRules,
  previewDateRange,
  jurisdictionProblem,
  profileProblem,
  safeSourceUrl,
  validDate,
} from "./tax-model";

const PROFILE: TaxProfile = {
  entity_id: "entity-a",
  version: 1,
  country: "IN",
  entity_kind: "COMPANY",
  period_start: "2026-04-01",
  period_end: "2027-03-31",
  jurisdiction: "IN",
  plugin_id: null,
  plugin_version: null,
  calculator_version: "decimal-tax-v1",
  status: "DRAFT",
  readiness: "NEEDS_RULES",
  source_refs: [],
  codes: [],
  snapshot_digest: "fixture-digest",
  created_at: "2026-10-18T00:00:00+00:00",
  created_by: "owner",
};
const clients: QueryClient[] = [];
function mount() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  clients.push(client);
  const view = render(
    <QueryClientProvider client={client}>
      <TaxPage />
    </QueryClientProvider>,
  );
  fireEvent.click(screen.getByRole("tab", { name: "Tax setup" }));
  return view;
}
beforeEach(() => {
  localStorage.clear();
  clearWorkspace();
  resolveActiveWorkspace({
    tenant_mappings: [
      { tenant_id: "tenant-a", label: "Alpha" },
      { tenant_id: "tenant-b", label: "Beta" },
    ],
    active_tenant_context: "tenant-a",
  });
  vi.spyOn(preferences, "getPreferences").mockResolvedValue({
    country: "IN",
    base_currency: "INR",
    business_type: "company",
    fiscal_year_start_month: 4,
    version: 1,
    updated_at: "2026-10-18T00:00:00+00:00",
  });
  vi.spyOn(workbench, "listExtensionPacks").mockResolvedValue({ items: [], next_cursor: null });
  vi.spyOn(taxV2Api, "registrations").mockResolvedValue({ registrations: [], can_configure: true });
  vi.spyOn(taxV2Api, "packs").mockResolvedValue({ packs: [], can_configure: true });
  vi.spyOn(taxV2Api, "profile").mockResolvedValue(null);
  vi.spyOn(taxV2Api, "profileRevision").mockResolvedValue(PROFILE);
  vi.spyOn(taxV2Api, "catalog").mockImplementation(async (params) => ({
    ...params,
    engines: [],
    entity_kinds: ["PERSONAL", "COMPANY"],
    can_configure: true,
    income_tax_available: false,
    filing_available: false,
  }));
  vi.spyOn(taxV2Api, "saveProfile").mockResolvedValue({
    receipt: { state: "SUCCEEDED" },
    effects: [],
  } as unknown as ExecutionResult);
});
afterEach(() => {
  cleanup();
  clients.splice(0).forEach((client) => client.clear());
  vi.restoreAllMocks();
  clearWorkspace();
});

async function fillProfile() {
  await screen.findByRole("heading", { name: "Let's set up your taxes" });
  fireEvent.change(screen.getByRole("combobox", { name: /^Country/ }), { target: { value: "IN" } });
  fireEvent.click(screen.getByRole("radio", { name: "Company" }));
  fireEvent.change(screen.getByLabelText(/Period starts/), { target: { value: "2026-04-01" } });
  fireEvent.change(screen.getByLabelText(/Period ends/), { target: { value: "2027-03-31" } });
  fireEvent.click(screen.getByRole("button", { name: "Find my rules" }));
  await screen.findByRole("radio");
  fireEvent.click(screen.getByRole("button", { name: "Review setup" }));
}

describe("tax setup journey", () => {
  it("reviews an incomplete profile and reuses the exact save identity after interruption", async () => {
    vi.mocked(taxV2Api.saveProfile).mockRejectedValueOnce(new Error("Connection interrupted"));
    mount();
    await fillProfile();
    expect(taxV2Api.saveProfile).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Save draft" }));
    await screen.findByText("Connection interrupted");
    const first = vi.mocked(taxV2Api.saveProfile).mock.calls[0];
    expect(first?.[0]).toMatchObject({
      country: "IN",
      entity_kind: "COMPANY",
      expected_version: 0,
      plugin_id: null,
    });
    vi.mocked(taxV2Api.profile).mockResolvedValue({ ...PROFILE, version: 2 });
    fireEvent.click(screen.getByRole("button", { name: "Save draft" }));
    await screen.findByRole("heading", { name: "Your tax profile" });
    expect(vi.mocked(taxV2Api.saveProfile).mock.calls[1]?.[1]).toBe(first?.[1]);
    expect(taxV2Api.profileRevision).toHaveBeenCalledWith(1, expect.any(Object));
    expect(screen.getByText("Draft · revision 1")).toBeVisible();
    expect(screen.getByRole("button", { name: "Choose rules" })).toBeVisible();
  });

  it("keeps read-only users from saving configuration", async () => {
    vi.mocked(taxV2Api.catalog).mockImplementation(async (params) => ({
      ...params,
      engines: [],
      entity_kinds: ["COMPANY"],
      can_configure: false,
      income_tax_available: false,
      filing_available: false,
    }));
    mount();
    await fillProfile();
    expect(screen.getByRole("button", { name: "Save draft" })).toBeDisabled();
    expect(taxV2Api.saveProfile).not.toHaveBeenCalled();
  });

  it("clears unsaved setup details when the active workspace changes", async () => {
    mount();
    await screen.findByRole("heading", { name: "Let's set up your taxes" });
    fireEvent.change(screen.getByLabelText(/Period starts/), { target: { value: "2026-04-01" } });
    fireEvent.click(screen.getByRole("radio", { name: "Personal" }));
    expect(screen.getByRole("radio", { name: "Personal" })).toBeChecked();
    act(() => selectWorkspace("tenant-b"));
    await waitFor(() => expect(screen.getByLabelText(/Period starts/)).toHaveValue(""));
    const profiles = screen.getByRole("radiogroup", { name: "Accounting profile" });
    expect(within(profiles).queryByRole("radio", { checked: true })).not.toBeInTheDocument();
    expect(taxV2Api.saveProfile).not.toHaveBeenCalled();
  });

  it("shows a profile read failure instead of guessing revision zero", async () => {
    vi.mocked(taxV2Api.profile).mockRejectedValue(new Error("Access denied"));
    mount();
    await screen.findByRole("heading", { name: "Tax setup could not load" });
    expect(screen.queryByRole("button", { name: "Save draft" })).not.toBeInTheDocument();
  });
});

describe("tax input boundaries", () => {
  it("validates calendar dates and separates taxpayer kinds from access roles", () => {
    expect(validDate("2026-02-30")).toBe(false);
    expect(validDate("2024-02-29")).toBe(true);
    expect(
      profileProblem({
        country: "IN",
        entity_kind: "COMPANY_OWNER",
        period_start: "2026-01-01",
        period_end: "2026-12-31",
      }),
    ).toMatch(/profile/);
    expect(
      profileProblem({
        country: "IN",
        entity_kind: "COMPANY",
        period_start: "2026-12-31",
        period_end: "2026-01-01",
      }),
    ).toMatch(/end date/);
  });

  it("keeps custom percentages exact and attaches them only to the selected jurisdiction", () => {
    const rule = {
      ...blankRule(),
      code: " EXAMPLE ",
      name: " Example ",
      jurisdiction: "US",
      components: [
        { name: " Component ", rate: "7.1250", account_number: "2000", compound: false },
      ],
    };
    expect(customRuleProblem([rule], [])).toMatch(/source/);
    expect(customRuleProblem([rule], ["fixture:approved-rule"])).toBeNull();
    const normalized = normalizeRules([rule], "IN")[0];
    expect(normalized?.jurisdiction).toBe("IN");
    expect(normalized?.components[0]?.rate).toBe("7.1250");
    expect(rule.jurisdiction).toBe("US");
  });

  it("renders executable or non-HTTP source references as plain text", () => {
    expect(safeSourceUrl("javascript:alert(1)")).toBeNull();
    expect(safeSourceUrl("data:text/html,unsafe")).toBeNull();
    expect(safeSourceUrl("bundled:tax/packs/in-gst.json@1")).toBeNull();
    expect(safeSourceUrl("https://example.com/rule")).toBe("https://example.com/rule");
  });

  it("intersects rule dates with the reporting period and disables unavailable rules", () => {
    const code = {
      ...blankRule(),
      id: null,
      is_active: true,
      effective_from: "2026-07-01",
      effective_to: "2026-12-31",
    };
    expect(previewDateRange(PROFILE, code)).toEqual({
      start: "2026-07-01",
      end: "2026-12-31",
      available: true,
    });
    expect(
      previewDateRange(PROFILE, { ...code, effective_from: "2028-01-01", effective_to: null })
        .available,
    ).toBe(false);
    expect(previewDateRange(PROFILE, { ...code, is_active: false }).available).toBe(false);
  });

  it("rejects cross-country custom jurisdictions and overlong rule codes", () => {
    expect(jurisdictionProblem("US", "US-CA")).toBeNull();
    expect(jurisdictionProblem("US", "GB")).toMatch(/country/);
    expect(
      customRuleProblem(
        [{ ...blankRule(), code: "A".repeat(32), name: "Fixture" }],
        ["fixture:source"],
      ),
    ).toMatch(/31/);
  });
});

describe("tax setup groups", () => {
  const group = (name: string) => screen.getByRole("button", { name });

  it("opens only the group that needs something done, each with its state in a line", async () => {
    vi.mocked(taxV2Api.profile).mockResolvedValue(PROFILE);
    mount();
    await screen.findByRole("heading", { name: "Your tax profile" });
    expect(group("Your tax profile")).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByText("Rules not chosen")).toBeVisible();
    expect(group("Tax registrations")).toHaveAttribute("aria-expanded", "false");
    expect(await screen.findByText("None on")).toBeVisible();
    expect(group("Rule packs")).toHaveAttribute("aria-expanded", "false");
    expect(await screen.findByText("None installed")).toBeVisible();
    fireEvent.click(group("Tax registrations"));
    expect(group("Tax registrations")).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByText("No tax registrations yet")).toBeVisible();
  });

  it("opens registrations when rules are chosen but nothing is on", async () => {
    vi.mocked(taxV2Api.profile).mockResolvedValue({
      ...PROFILE,
      plugin_id: "in-gst",
      plugin_version: "2026.1.0",
      readiness: "REVIEW_REQUIRED",
    });
    mount();
    expect(await screen.findByText("No tax registrations yet")).toBeVisible();
    expect(group("Your tax profile")).toHaveAttribute("aria-expanded", "false");
  });
});

describe("India-only tabs", () => {
  const tabNames = () => screen.queryAllByRole("tab").map((tab) => tab.textContent);

  it("lists GST preparation only for India, and never while the country is loading", () => {
    expect(taxTabs("IN", false).map((t) => t.key)).toEqual(["returns", "papers", "setup"]);
    expect(taxTabs("in", false)[0]!.key).toBe("returns");
    for (const country of ["GB", "US", "DE", "", null, undefined])
      expect(taxTabs(country, false).map((t) => t.key)).toEqual(["setup"]);
    expect(taxTabs("IN", true).map((t) => t.key)).toEqual(["setup"]);
  });

  it("shows the Returns tab for an Indian workspace and not for a British one", async () => {
    const client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
    clients.push(client);
    const view = render(
      <QueryClientProvider client={client}>
        <TaxPage />
      </QueryClientProvider>,
    );
    // Country not known yet: no Returns tab.
    expect(tabNames().some((name) => name?.includes("Returns"))).toBe(false);
    await waitFor(() => expect(tabNames()[0]).toContain("Returns"));
    view.unmount();

    vi.spyOn(preferences, "getPreferences").mockResolvedValue({
      country: "GB",
      base_currency: "GBP",
      business_type: "company",
      fiscal_year_start_month: 4,
      version: 1,
      updated_at: "2026-10-18T00:00:00+00:00",
    });
    const other = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
    clients.push(other);
    render(
      <QueryClientProvider client={other}>
        <TaxPage />
      </QueryClientProvider>,
    );
    await waitFor(() => expect(screen.getByRole("tab", { name: "Tax setup" })).toBeInTheDocument());
    await act(async () => {});
    expect(tabNames().some((name) => name?.includes("Returns"))).toBe(false);
    expect(screen.getByRole("tab", { selected: true })).toHaveTextContent("Tax setup");
  });
});
