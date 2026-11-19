import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { configureClientEnvironment, resetClientEnvironment } from "@finops/api-client";

import { PayeePicker, type PayeeOption } from "./PayeePicker";

const json = (data: unknown, status = 200) =>
  new Response(JSON.stringify(data), { status, headers: { "content-type": "application/json" } });

const MAIN = {
  beneficiary_id: "ben-1",
  party_id: "party-1",
  label: "Main account",
  currency: "INR",
  account_display: "****7890",
  status: "ACTIVE",
  current_revision: 1,
  row_version: 1,
};

let payees: (typeof MAIN)[];
let listFails: boolean;
let listCalls: number;
let commands: string[];

beforeEach(() => {
  payees = [MAIN];
  listFails = false;
  listCalls = 0;
  commands = [];
  configureClientEnvironment({
    apiBaseUrl: "http://finance.test",
    getAccessToken: () => "token",
    getTenantId: () => "tenant-1",
    fetchImpl: vi.fn(async (input: RequestInfo | URL, init: RequestInit = {}) => {
      const url = new URL(String(input));
      if (url.pathname.endsWith("/commercial/list_beneficiaries")) {
        listCalls += 1;
        expect(url.searchParams.get("party_id")).toBe("party-1");
        return listFails
          ? json({ error: { reason: "Nope" } }, 500)
          : json({ ok: true, data: { items: payees } });
      }
      // The capability report (vault readiness) is not a command.
      if (url.pathname.endsWith("/capabilities"))
        return json({ ok: true, data: { operations: [] } });
      const op = url.pathname.split("/commands/")[1] ?? url.pathname;
      commands.push(op);
      if (op === "commercial.bank_detail.store")
        return json({
          receipt: {
            state: "SUCCEEDED",
            result: { secret_ref: "bds_x", account_display: "****4321" },
          },
          effects: [],
        });
      if (op === "commercial.beneficiary.register") {
        const body = JSON.parse(String(init.body)) as { payload: Record<string, string> };
        payees = [
          ...payees,
          {
            ...MAIN,
            beneficiary_id: "ben-2",
            label: body.payload.label!,
            currency: body.payload.currency!,
            account_display: body.payload.account_display!,
          },
        ];
        return json({
          receipt: {
            state: "SUCCEEDED",
            result: { beneficiary_id: "ben-2", status: "ACTIVE", revision: 1 },
          },
          effects: [],
        });
      }
      throw new Error(`Unexpected call: ${url.pathname}`);
    }) as typeof fetch,
  });
});
afterEach(() => {
  cleanup();
  resetClientEnvironment();
  vi.restoreAllMocks();
});

function Harness({
  partyId,
  onPick,
}: {
  partyId: string | null;
  onPick?: (payee: PayeeOption | null) => void;
}) {
  const [value, setValue] = useState<PayeeOption | null>(null);
  return (
    <PayeePicker
      partyId={partyId}
      currency="INR"
      value={value}
      onChange={(payee) => {
        setValue(payee);
        onPick?.(payee);
      }}
    />
  );
}

function mount(partyId: string | null, onPick?: (payee: PayeeOption | null) => void) {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const view = render(
    <QueryClientProvider client={client}>
      <Harness partyId={partyId} onPick={onPick} />
    </QueryClientProvider>,
  );
  return { client, ...view };
}

describe("PayeePicker", () => {
  it("is disabled with help text until a vendor is chosen", () => {
    mount(null);
    expect(screen.getByRole("combobox", { name: /Payee bank account/ })).toBeDisabled();
    expect(screen.getByText("Choose a vendor first")).toBeVisible();
    expect(listCalls).toBe(0);
  });

  it("lists the vendor's payees by name, masked number and currency, and selects one", async () => {
    const user = userEvent.setup();
    const onPick = vi.fn();
    mount("party-1", onPick);
    expect(screen.getByText("Needed to pay this bill")).toBeVisible();
    await user.click(screen.getByRole("combobox", { name: /Payee bank account/ }));
    await user.click(await screen.findByText("Main account, ****7890, INR"));
    expect(onPick).toHaveBeenCalledWith(
      expect.objectContaining({ id: "ben-1", label: "Main account, ****7890, INR" }),
    );
    expect(screen.getByRole("combobox", { name: /Payee bank account/ })).toHaveTextContent(
      "Main account, ****7890, INR",
    );
  });

  it("says so when the vendor has no bank details yet", async () => {
    payees = [];
    const user = userEvent.setup();
    mount("party-1");
    await user.click(screen.getByRole("combobox", { name: /Payee bank account/ }));
    expect(await screen.findByText("No bank details on file for this vendor.")).toBeVisible();
    expect(screen.getByRole("button", { name: "Add bank details" })).toBeVisible();
  });

  it("shows a retry when the list can't load", async () => {
    listFails = true;
    const user = userEvent.setup();
    mount("party-1");
    await user.click(screen.getByRole("combobox", { name: /Payee bank account/ }));
    expect(await screen.findByText("Couldn’t load results.")).toBeVisible();
    listFails = false;
    await user.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByText("Main account, ****7890, INR")).toBeVisible();
  });

  it("adds bank details from the footer, selects the new payee and refreshes the list", async () => {
    const user = userEvent.setup();
    const onPick = vi.fn();
    const { client } = mount("party-1", onPick);
    const invalidate = vi.spyOn(client, "invalidateQueries");
    await user.click(screen.getByRole("combobox", { name: /Payee bank account/ }));
    await user.click(await screen.findByRole("button", { name: "Add bank details" }));

    const dialog = await screen.findByRole("dialog", { name: "Add bank details" });
    expect(within(dialog).getByRole("combobox", { name: "Currency" })).toHaveTextContent("INR");
    await user.type(within(dialog).getByLabelText(/Account number/), "9876 5432 10");
    await user.click(within(dialog).getByRole("button", { name: "Save payee" }));

    await waitFor(() => expect(onPick).toHaveBeenCalledTimes(1));
    expect(onPick).toHaveBeenCalledWith(
      expect.objectContaining({ id: "ben-2", label: "Main account, ****4321, INR" }),
    );
    expect(commands).toEqual(["commercial.bank_detail.store", "commercial.beneficiary.register"]);
    expect(invalidate).toHaveBeenCalledWith({
      queryKey: expect.arrayContaining(["beneficiaries", "party-1"]),
    });
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(screen.getByRole("combobox", { name: /Payee bank account/ })).toHaveTextContent(
      "Main account, ****4321, INR",
    );
    // The number is nowhere on the page afterwards.
    expect(document.body.innerHTML).not.toContain("9876543210");
  });
});
