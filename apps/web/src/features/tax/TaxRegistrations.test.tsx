import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  taxV2Api,
  type ExecutionResult,
  type TaxPack,
  type TaxRegistration,
} from "@finops/api-client";

import { TaxRegistrations, enableOptions } from "./TaxRegistrations";

const GST: TaxRegistration = {
  id: "reg-1",
  pack_id: "in-gst",
  pack_version: "2026.1.0",
  jurisdiction: "IN",
  registration_number: "27AAAPL1234C1ZV",
  is_active: true,
  display_name: "India GST",
  registration_label: "GSTIN",
  active_code_count: 14,
  enabled_at: "2026-11-01T00:00:00+00:00",
  disabled_at: null,
  upgraded_from_version: null,
  update_available: false,
};
const PACKS: TaxPack[] = [
  {
    pack_id: "in-gst",
    version: "2026.1.0",
    display_name: "India GST",
    registration_label: "GSTIN",
    registration_hint: null,
    notes: null,
    approximate: false,
    jurisdictions: [{ id: "IN", name: "India", code_count: 14, codes: [] }],
  },
  {
    pack_id: "sg-gst",
    version: "2026.1.0",
    display_name: "Singapore GST",
    registration_label: "GST registration no.",
    registration_hint: null,
    notes: null,
    approximate: false,
    jurisdictions: [{ id: "SG", name: "Singapore", code_count: 2, codes: ["GST-SG-9"] }],
  },
];
const OK = { receipt: { state: "SUCCEEDED" }, effects: [] } as unknown as ExecutionResult;

function mount(country = "IN", notice?: string) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  return render(
    <QueryClientProvider client={client}>
      <TaxRegistrations tenant="tenant-a" country={country} notice={notice} />
    </QueryClientProvider>,
  );
}
function reads(registrations: TaxRegistration[], canConfigure = true) {
  vi.spyOn(taxV2Api, "registrations").mockResolvedValue({
    registrations,
    can_configure: canConfigure,
  });
  vi.spyOn(taxV2Api, "packs").mockResolvedValue({ packs: PACKS, can_configure: canConfigure });
}

beforeEach(() => vi.restoreAllMocks());
afterEach(() => vi.restoreAllMocks());

describe("enableOptions", () => {
  it("offers only jurisdictions of the country that are not already on", () => {
    expect(enableOptions(PACKS, [GST], "IN")).toEqual([]);
    expect(enableOptions(PACKS, [], "IN").map((o) => o.value)).toEqual(["in-gst:IN"]);
    expect(enableOptions(PACKS, [{ ...GST, is_active: false }], "IN")).toHaveLength(1);
    expect(enableOptions(PACKS, [], "SG").map((o) => o.label)).toEqual([
      "Singapore GST · Singapore",
    ]);
  });
});

describe("TaxRegistrations", () => {
  it("shows a loading state, then the registration with its status in words", async () => {
    reads([GST]);
    mount();
    expect(screen.getByRole("status", { name: "Loading registrations" })).toBeInTheDocument();
    expect(await screen.findByText("India GST · IN")).toBeInTheDocument();
    expect(screen.getByText("On")).toBeInTheDocument();
    expect(screen.getByText(/GSTIN: 27AAAPL1234C1ZV/)).toBeInTheDocument();
    expect(screen.getByText("14")).toBeInTheDocument();
    expect(screen.queryByText("Update available")).not.toBeInTheDocument();
  });

  it("explains an empty list with one action when a pack exists for the country", async () => {
    reads([]);
    mount("SG");
    expect(
      await screen.findByText(/No tax registrations are on for Singapore/),
    ).toBeInTheDocument();
    expect(screen.getAllByRole("button", { name: "Enable a registration" }).length).toBeGreaterThan(
      0,
    );
  });

  it("shows a read failure with a way to retry", async () => {
    const registrations = vi
      .spyOn(taxV2Api, "registrations")
      .mockRejectedValueOnce(new Error("The tax service is unavailable."))
      .mockResolvedValue({ registrations: [GST], can_configure: true });
    vi.spyOn(taxV2Api, "packs").mockResolvedValue({ packs: PACKS, can_configure: true });
    mount();
    expect(await screen.findByText("The tax service is unavailable.")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByText("India GST · IN")).toBeInTheDocument();
    expect(registrations).toHaveBeenCalledTimes(2);
  });

  it("hides every action for a read-only member", async () => {
    reads([{ ...GST, update_available: true }], false);
    mount();
    expect(await screen.findByText("India GST · IN")).toBeInTheDocument();
    expect(screen.getByText("Update available")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Turn off" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Update" })).not.toBeInTheDocument();
    expect(screen.getByText("A workspace owner can change tax registrations.")).toBeInTheDocument();
  });

  it("states what turning off does before it runs, and sends only the registration id", async () => {
    reads([GST]);
    const disable = vi.spyOn(taxV2Api, "disableRegistration").mockResolvedValue(OK);
    mount();
    await userEvent.click(await screen.findByRole("button", { name: "Turn off" }));
    const dialog = await screen.findByRole("dialog", { name: "Turn off India GST?" });
    expect(within(dialog).getByText(/Turns off 14 tax codes/)).toBeInTheDocument();
    expect(within(dialog).getByText(/keep their tax details/)).toBeInTheDocument();
    expect(disable).not.toHaveBeenCalled();
    await userEvent.click(within(dialog).getByRole("button", { name: "Turn off" }));
    await waitFor(() => expect(disable).toHaveBeenCalledTimes(1));
    expect(disable.mock.calls[0]![0]).toBe("reg-1");
    expect(await screen.findByText(/India GST is turned off/)).toBeInTheDocument();
  });

  it("updates a registration that has a newer version", async () => {
    reads([{ ...GST, update_available: true }]);
    const upgrade = vi.spyOn(taxV2Api, "upgradeRegistration").mockResolvedValue(OK);
    mount();
    await userEvent.click(await screen.findByRole("button", { name: "Update" }));
    const dialog = await screen.findByRole("dialog", { name: "Update India GST" });
    expect(within(dialog).getByText(/from version 2026.1.0/)).toBeInTheDocument();
    await userEvent.click(within(dialog).getByRole("button", { name: "Update" }));
    await waitFor(() => expect(upgrade).toHaveBeenCalledWith("reg-1", expect.any(String)));
  });

  it("enables a registration for the country with an optional number", async () => {
    reads([]);
    const enable = vi.spyOn(taxV2Api, "enableRegistration").mockResolvedValue(OK);
    mount("SG");
    await userEvent.click(
      (await screen.findAllByRole("button", { name: "Enable a registration" }))[0]!,
    );
    const dialog = await screen.findByRole("dialog", { name: "Enable a registration" });
    const confirm = within(dialog).getByRole("button", { name: "Enable" });
    expect(confirm).toBeDisabled();
    await userEvent.click(within(dialog).getByRole("combobox", { name: "Tax system" }));
    await userEvent.click(await screen.findByRole("option", { name: "Singapore GST · Singapore" }));
    expect(within(dialog).getByText(/Creates 2 tax codes for Singapore GST/)).toBeInTheDocument();
    await userEvent.type(within(dialog).getByLabelText("GST registration no."), "M12345678X");
    await userEvent.click(within(dialog).getByRole("button", { name: "Enable" }));
    await waitFor(() => expect(enable).toHaveBeenCalledTimes(1));
    expect(enable.mock.calls[0]![0]).toEqual({
      pack_id: "sg-gst",
      jurisdiction: "SG",
      registration_number: "M12345678X",
    });
  });

  it("shows why a change failed and keeps the dialog open to retry", async () => {
    reads([GST]);
    vi.spyOn(taxV2Api, "disableRegistration").mockRejectedValue(
      new Error("tax_conflict: another change is in progress"),
    );
    mount();
    await userEvent.click(await screen.findByRole("button", { name: "Turn off" }));
    const dialog = await screen.findByRole("dialog");
    await userEvent.click(within(dialog).getByRole("button", { name: "Turn off" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent(
      "another change is in progress",
    );
    expect(within(dialog).getByRole("button", { name: "Turn off" })).toBeEnabled();
  });

  it("shows the notice a profile save leaves", async () => {
    reads([GST]);
    mount("IN", "Tax profile saved and its registration is on.");
    expect(
      await screen.findByText("Tax profile saved and its registration is on."),
    ).toBeInTheDocument();
  });
});
