import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  financeV2Api,
  gstReturnsApi,
  taxV2Api,
  type ExecutionResult,
  type TaxPack,
  type TaxRegistration,
} from "@finops/api-client";

import { TaxRegistrations, accountsAdded, enableOptions } from "./TaxRegistrations";

const GST: TaxRegistration = {
  id: "reg-1",
  pack_id: "in-gst",
  pack_version: "2026.1.0",
  jurisdiction: "IN",
  registration_number: "27AAAPL1234C1ZV",
  account_map: { CGST_PAYABLE: "2110", SGST_PAYABLE: "2120", IGST_PAYABLE: "2130" },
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
    account_roles: [],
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
    account_roles: [],
    jurisdictions: [{ id: "SG", name: "Singapore", code_count: 2, codes: ["GST-SG-9"] }],
  },
];
/** The bundled revision that chooses the rate from the item and adds input accounts. */
const NEWER_GST: TaxPack = {
  ...PACKS[0]!,
  version: "2026.2.0",
  notes:
    "2026.2.0 chooses the rate from each item's tax category and posts input tax on new bills to separate credit accounts. Lines whose item has no GST category will need a tax code before you issue.",
  account_roles: [
    {
      role: "CGST_PAYABLE",
      suggested_number: "2110",
      suggested_name: "CGST payable",
      account_type: "LIABILITY",
    },
    {
      role: "SGST_PAYABLE",
      suggested_number: "2120",
      suggested_name: "SGST payable",
      account_type: "LIABILITY",
    },
    {
      role: "IGST_PAYABLE",
      suggested_number: "2130",
      suggested_name: "IGST payable",
      account_type: "LIABILITY",
    },
    {
      role: "CGST_INPUT",
      suggested_number: "1410",
      suggested_name: "Input CGST credit",
      account_type: "ASSET",
    },
    {
      role: "SGST_INPUT",
      suggested_number: "1420",
      suggested_name: "Input SGST/UTGST credit",
      account_type: "ASSET",
    },
    {
      role: "IGST_INPUT",
      suggested_number: "1430",
      suggested_name: "Input IGST credit",
      account_type: "ASSET",
    },
  ],
};
const OK = { receipt: { state: "SUCCEEDED" }, effects: [] } as unknown as ExecutionResult;

function mount(country = "IN", notice?: string) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  return render(
    <QueryClientProvider client={client}>
      <TaxRegistrations tenant="tenant-a" country={country} notice={notice} />
    </QueryClientProvider>,
  );
}
function reads(registrations: TaxRegistration[], canConfigure = true, packs: TaxPack[] = PACKS) {
  vi.spyOn(taxV2Api, "registrations").mockResolvedValue({
    registrations,
    can_configure: canConfigure,
  });
  vi.spyOn(taxV2Api, "packs").mockResolvedValue({ packs, can_configure: canConfigure });
}

beforeEach(() => vi.restoreAllMocks());
afterEach(() => vi.restoreAllMocks());

describe("enableOptions", () => {
  it("offers only jurisdictions of the country that are not already on", () => {
    const sales = { ...GST, pack_id: "sg-gst", jurisdiction: "SG" };
    expect(enableOptions(PACKS, [sales], "SG")).toEqual([]);
    expect(enableOptions(PACKS, [], "IN").map((o) => o.value)).toEqual(["in-gst:IN"]);
    expect(enableOptions(PACKS, [{ ...GST, is_active: false }], "IN")).toHaveLength(1);
    expect(enableOptions(PACKS, [], "SG").map((o) => o.label)).toEqual([
      "Singapore GST · Singapore",
    ]);
  });
});

describe("accountsAdded", () => {
  it("lists the roles the registration was never given an account for, in the pack's order", () => {
    expect(accountsAdded(NEWER_GST, GST).map((a) => a.suggested_number)).toEqual([
      "1410",
      "1420",
      "1430",
    ]);
    expect(accountsAdded(PACKS[0], GST)).toEqual([]);
    expect(accountsAdded(undefined, GST)).toEqual([]);
    const mapped = { ...GST, account_map: { ...GST.account_map, CGST_INPUT: "1415" } };
    expect(accountsAdded(NEWER_GST, mapped).map((a) => a.role)).toEqual([
      "SGST_INPUT",
      "IGST_INPUT",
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
    expect(await screen.findByText("No tax registrations yet")).toBeInTheDocument();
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
    expect(within(dialog).queryByRole("list", { name: "Accounts added" })).not.toBeInTheDocument();
    await userEvent.click(within(dialog).getByRole("button", { name: "Update" }));
    await waitFor(() => expect(upgrade).toHaveBeenCalledWith("reg-1", expect.any(String)));
  });

  it("says both things the India update changes and names the accounts it adds before it runs", async () => {
    reads([{ ...GST, update_available: true }], true, [NEWER_GST, PACKS[1]!]);
    const upgrade = vi.spyOn(taxV2Api, "upgradeRegistration").mockResolvedValue(OK);
    mount();
    await userEvent.click(await screen.findByRole("button", { name: "Update" }));
    const dialog = await screen.findByRole("dialog", { name: "Update India GST" });
    expect(
      within(dialog).getByText(/from version 2026.1.0 to version 2026.2.0/),
    ).toBeInTheDocument();
    expect(
      within(dialog).getByText(/chooses the rate from each item's tax category/),
    ).toBeInTheDocument();
    expect(
      within(dialog).getByText(/posts input tax on new bills to separate credit accounts/),
    ).toBeInTheDocument();
    expect(within(dialog).getByText(/dropped codes turn off/)).toBeInTheDocument();
    const accounts = within(dialog).getByRole("list", { name: "Accounts added" });
    expect(
      within(accounts)
        .getAllByRole("listitem")
        .map((li) => li.textContent),
    ).toEqual(["1410 Input CGST credit", "1420 Input SGST/UTGST credit", "1430 Input IGST credit"]);
    expect(upgrade).not.toHaveBeenCalled();
    await userEvent.click(within(dialog).getByRole("button", { name: "Update" }));
    await waitFor(() => expect(upgrade).toHaveBeenCalledTimes(1));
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
    expect(within(dialog).getByText(/Creates 2 tax codes/)).toBeInTheDocument();
    await userEvent.type(within(dialog).getByLabelText("GST registration no."), "M12345678X");
    await userEvent.click(within(dialog).getByRole("button", { name: "Enable" }));
    await waitFor(() => expect(enable).toHaveBeenCalledTimes(1));
    expect(enable.mock.calls[0]![0]).toEqual({
      pack_id: "sg-gst",
      jurisdiction: "SG",
      registration_number: "M12345678X",
    });
  });

  it("marks rates as unverified defaults, only for a pack flagged approximate", async () => {
    const approximate: TaxPack = { ...PACKS[1]!, approximate: true };
    reads([], true, [approximate, PACKS[0]!]);
    mount("SG");
    await userEvent.click(
      (await screen.findAllByRole("button", { name: "Enable a registration" }))[0]!,
    );
    const dialog = await screen.findByRole("dialog", { name: "Enable a registration" });
    await userEvent.click(within(dialog).getByRole("combobox", { name: "Tax system" }));
    await userEvent.click(await screen.findByRole("option", { name: "Singapore GST · Singapore" }));
    expect(within(dialog).getByText("Default rates, unverified")).toBeInTheDocument();
  });

  it("does not say it for a pack that is not approximate", async () => {
    reads([]);
    mount("SG");
    await userEvent.click(
      (await screen.findAllByRole("button", { name: "Enable a registration" }))[0]!,
    );
    const dialog = await screen.findByRole("dialog", { name: "Enable a registration" });
    await userEvent.click(within(dialog).getByRole("combobox", { name: "Tax system" }));
    await userEvent.click(await screen.findByRole("option", { name: "Singapore GST · Singapore" }));
    expect(within(dialog).queryByText("Default rates, unverified")).not.toBeInTheDocument();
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

describe("several GSTINs", () => {
  const KARNATAKA: TaxRegistration = {
    ...GST,
    id: "reg-2",
    registration_number: "29AAAPL1234C1ZR",
    code_suffix: "-29",
    is_default: false,
  };
  const both = [{ ...GST, is_default: true }, KARNATAKA];

  it("offers another GSTIN of the company, and nothing else twice", () => {
    const options = enableOptions(PACKS, [GST], "IN");
    expect(options.map(({ label, another }) => [label, another])).toEqual([
      ["India GST · another GSTIN", true],
    ]);
    expect(enableOptions(PACKS, [{ ...GST, pack_id: "sg-gst", jurisdiction: "SG" }], "SG")).toEqual(
      [],
    );
  });

  it("says nothing about defaults or numbers while there is one", async () => {
    vi.spyOn(taxV2Api, "registrations").mockResolvedValue({
      registrations: [{ ...GST, is_default: true }],
      can_configure: true,
    });
    mount();
    await screen.findByText(/GSTIN: 27AAAPL1234C1ZV/);
    expect(screen.queryByText("Default")).toBeNull();
    expect(screen.queryByRole("button", { name: /Document numbers|default/ })).toBeNull();
  });

  it("changes the default after a yes", async () => {
    vi.spyOn(taxV2Api, "registrations").mockResolvedValue({
      registrations: both,
      can_configure: true,
    });
    const change = vi
      .spyOn(gstReturnsApi, "setDefaultRegistration")
      .mockResolvedValue({ registration_id: "reg-2", is_default: true });
    const user = userEvent.setup();
    mount();
    expect(await screen.findByText("Default")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Make 29AAAPL1234C1ZR the default" }));
    const dialog = within(await screen.findByRole("dialog"));
    expect(change).not.toHaveBeenCalled();
    await user.click(dialog.getByRole("button", { name: "Make default" }));
    await waitFor(() => expect(change).toHaveBeenCalledWith("reg-2", expect.any(String)));
    expect(
      await screen.findByText("Documents use 29AAAPL1234C1ZR unless you choose another."),
    ).toBeVisible();
  });

  it("gives a GSTIN its own numbers, never live before they are its own", async () => {
    vi.spyOn(taxV2Api, "registrations").mockResolvedValue({
      registrations: both,
      can_configure: true,
    });
    const steps: unknown[] = [];
    vi.spyOn(financeV2Api, "commandWithRecovery").mockImplementation(async (_op, payload) => {
      const { kind, prefix, is_active } = payload as Record<string, unknown>;
      steps.push([kind, prefix, is_active]);
      return {
        receipt: { state: "SUCCEEDED", result: { series_id: `s-${String(kind)}` } },
        effects: [],
      } as unknown as ExecutionResult;
    });
    vi.spyOn(gstReturnsApi, "assignSeries").mockImplementation(async (input) => {
      steps.push(input);
      return input;
    });
    const user = userEvent.setup();
    mount();
    await user.click(
      await screen.findByRole("button", { name: "Document numbers for 29AAAPL1234C1ZR" }),
    );
    const dialog = within(await screen.findByRole("dialog", { name: "Document numbers" }));
    const notes = dialog.getByRole("textbox", { name: /Credit notes start with/ });
    expect(dialog.getByText("First: INV-29-1")).toBeVisible();
    await user.clear(notes);
    await user.type(notes, "INV-29-");
    await user.click(dialog.getByRole("button", { name: "Save" }));
    expect(dialog.getByText("Use a different start from invoices.")).toBeVisible();
    expect(steps).toEqual([]);
    await user.clear(notes);
    await user.type(notes, "CN/29/");
    await user.click(dialog.getByRole("button", { name: "Save" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(steps).toEqual([
      ["INVOICE", "INV-29-", false],
      { series_id: "s-INVOICE", registration_id: "reg-2" },
      ["INVOICE", "INV-29-", true],
      ["CREDIT_NOTE", "CN/29/", false],
      { series_id: "s-CREDIT_NOTE", registration_id: "reg-2" },
      ["CREDIT_NOTE", "CN/29/", true],
    ]);
  });
});
