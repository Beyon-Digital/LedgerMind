import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { configureClientEnvironment, resetClientEnvironment } from "@finops/api-client";

import { clearWorkspace, resolveActiveWorkspace } from "../../lib/active-workspace";
import { ExpensePage } from "./ExpensePage";

const TENANT = "expense-form-tenant";
const json = (data: unknown, status = 200) =>
  new Response(JSON.stringify(data), { status, headers: { "content-type": "application/json" } });
const party = (id: string, name: string) => ({
  party_id: id,
  display_name: name,
  party_kind: "PERSON",
  status: "ACTIVE",
  external_ref: null,
  roles: ["PAYEE"],
  email: null,
  phone: null,
  tax_id: null,
  row_version: 1,
  sort_key: name,
});

type Call = { path: string; url: URL; body: Record<string, unknown> | null };
let calls: Call[];
let employees: ReturnType<typeof party>[];
let submitState: "SUCCEEDED" | "DENIED";
let createState: "SUCCEEDED" | "FAILED";
let client: QueryClient;

const commandCalls = (op: string) => calls.filter((c) => c.path.endsWith(`/commands/${op}`));

beforeEach(() => {
  calls = [];
  employees = [party("emp-1", "Asha Rao"), party("emp-3", "Meera Nair")];
  submitState = "SUCCEEDED";
  createState = "SUCCEEDED";
  clearWorkspace();
  resolveActiveWorkspace({
    tenant_mappings: [{ tenant_id: TENANT }],
    active_tenant_context: TENANT,
  });
  window.history.replaceState({}, "", "/app/tools/expense");
  configureClientEnvironment({
    apiBaseUrl: "http://finance.test",
    getAccessToken: () => "test",
    getTenantId: () => TENANT,
    fetchImpl: vi.fn(async (input, init: RequestInit = {}) => {
      const url = new URL(String(input));
      const path = url.pathname;
      const body = typeof init.body === "string" ? JSON.parse(init.body) : null;
      calls.push({ path, url, body });
      if (path.endsWith("/context/active_primary_book")) return json({ ok: true, data: "book-1" });
      if (path.endsWith("/context/get_entity_profile"))
        return json({ ok: true, data: { functional_currency: "INR", display_name: "Acme" } });
      if (path.endsWith("/commercial/search_parties"))
        return json({ ok: true, data: { items: employees, next_cursor: null } });
      if (path.endsWith("/commands/commercial.party.create")) {
        if (createState === "FAILED")
          return json({
            receipt: { state: "FAILED", error_reason: "Employee names must be unique." },
            effects: [],
          });
        employees = [...employees, party("emp-2", "Dev Patel")];
        return json({
          receipt: { state: "SUCCEEDED", result: { party_id: "emp-2" } },
          effects: [],
        });
      }
      if (path.endsWith("/commands/expenses.claim.register"))
        return json({
          receipt: { state: "SUCCEEDED", result: { claim: { claim_id: "claim-77" } } },
          effects: [],
        });
      if (path.endsWith("/commands/expenses.claim.submit"))
        return json({
          receipt: {
            state: submitState,
            result: {},
            error_code: submitState === "DENIED" ? "POLICY_DENY" : null,
          },
          effects: [],
        });
      throw new Error(`Unexpected transport call: ${path}`);
    }),
  });
  client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
});

afterEach(() => {
  cleanup();
  client?.clear();
  clearWorkspace();
  resetClientEnvironment();
  vi.restoreAllMocks();
});

function mount() {
  return render(
    <QueryClientProvider client={client}>
      <ExpensePage />
    </QueryClientProvider>,
  );
}

async function fillLine(user: ReturnType<typeof userEvent.setup>) {
  await user.type(await screen.findByPlaceholderText("Taxi to client site"), "Taxi to client");
  await user.type(screen.getByPlaceholderText("0.00"), "420.50");
}

describe("claim form", () => {
  it("shows only the claimant, the line and the receipt, with the rest one tap away", async () => {
    const user = userEvent.setup();
    mount();
    await screen.findByRole("combobox", { name: /Claimant/ });
    expect(screen.queryByLabelText(/Claim reference/)).toBeNull();
    expect(screen.queryByLabelText(/Report date/)).toBeNull();
    expect(screen.queryByLabelText(/^Memo/)).toBeNull();
    expect(screen.getByLabelText("Add a receipt")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "More details" }));
    expect((screen.getByLabelText(/Claim reference/) as HTMLInputElement).value).toMatch(/^EXP-/);
    expect(screen.getByLabelText(/Report date/)).toHaveValue(new Date().toISOString().slice(0, 10));
    expect(screen.getByLabelText(/^Memo/)).toBeInTheDocument();
  });

  it("claims for the only employee without asking, and keeps the claimant under more details", async () => {
    const user = userEvent.setup();
    employees = [party("emp-1", "Asha Rao")];
    mount();
    await fillLine(user);
    expect(screen.queryByRole("combobox", { name: /Claimant/ })).toBeNull();
    await waitFor(() =>
      expect(screen.getByRole("button", { name: "Submit expense" })).toBeEnabled(),
    );
    await user.click(screen.getByRole("button", { name: "More details" }));
    expect(screen.getByRole("combobox", { name: /Claimant/ })).toHaveTextContent("Asha Rao");
    await user.click(screen.getByRole("button", { name: "Submit expense" }));
    await waitFor(() =>
      expect(window.location.pathname).toBe("/app/tools/expense/claim-77/submitted"),
    );
    expect(commandCalls("expenses.claim.register")[0]!.body!.payload).toMatchObject({
      employee_party_id: "emp-1",
    });
  });

  it("picks the claimant by name, with no id field", async () => {
    const user = userEvent.setup();
    mount();
    await screen.findByRole("combobox", { name: /Claimant/ });
    expect(screen.queryByPlaceholderText(/party id/i)).toBeNull();
    await user.click(screen.getByRole("combobox", { name: /Claimant/ }));
    await user.click(await screen.findByRole("option", { name: /Asha Rao/ }));
    expect(screen.getByRole("combobox", { name: /Claimant/ })).toHaveTextContent("Asha Rao");
    const search = calls.find((c) => c.path.endsWith("/commercial/search_parties"));
    expect(search!.url.searchParams.get("role")).toBe("PAYEE");
  });

  it("keeps submit disabled and says what is missing until a claimant is chosen", async () => {
    const user = userEvent.setup();
    mount();
    await fillLine(user);
    expect(screen.getByRole("button", { name: "Submit expense" })).toBeDisabled();
    expect(screen.getByText(/Still needed: claimant/)).toBeVisible();
  });

  it("adds an employee from the picker and selects them", async () => {
    const user = userEvent.setup();
    mount();
    await user.click(await screen.findByRole("combobox", { name: /Claimant/ }));
    await user.click(await screen.findByRole("button", { name: "Add employee" }));
    const dialog = await screen.findByRole("dialog", { name: "Add employee" });

    // Name is required.
    await user.click(within(dialog).getByRole("button", { name: "Save employee" }));
    expect(await within(dialog).findByText("Enter the employee's name.")).toBeVisible();
    expect(commandCalls("commercial.party.create")).toHaveLength(0);

    await user.type(within(dialog).getByLabelText(/Name/), "Dev Patel");
    await user.type(within(dialog).getByLabelText(/Email/), "dev@example.com");
    await user.click(within(dialog).getByRole("button", { name: "Save employee" }));

    await waitFor(() => expect(commandCalls("commercial.party.create")).toHaveLength(1));
    expect(commandCalls("commercial.party.create")[0]!.body!.payload).toEqual({
      display_name: "Dev Patel",
      party_kind: "PERSON",
      external_ref: null,
      notes: "",
      roles: ["PAYEE"],
      addresses: [],
      channels: [
        {
          channel_key: "primary-email",
          channel: "EMAIL",
          channel_value: "dev@example.com",
          is_primary: true,
        },
      ],
      tax_identities: [],
    });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(screen.getByRole("combobox", { name: /Claimant/ })).toHaveTextContent("Dev Patel");
  });

  it("shows a failed employee save inline and keeps the dialog open", async () => {
    const user = userEvent.setup();
    createState = "FAILED";
    mount();
    await user.click(await screen.findByRole("combobox", { name: /Claimant/ }));
    await user.click(await screen.findByRole("button", { name: "Add employee" }));
    const dialog = await screen.findByRole("dialog", { name: "Add employee" });
    await user.type(within(dialog).getByLabelText(/Name/), "Dev Patel");
    await user.click(within(dialog).getByRole("button", { name: "Save employee" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent(
      "Employee names must be unique.",
    );
    expect(screen.getByRole("dialog", { name: "Add employee" })).toBeVisible();
    // The page behind the open dialog is hidden from assistive tech.
    expect(screen.getByRole("combobox", { name: /Claimant/, hidden: true })).toHaveTextContent(
      "Select an employee",
    );
  });

  async function chooseAsha(user: ReturnType<typeof userEvent.setup>) {
    await user.click(await screen.findByRole("combobox", { name: /Claimant/ }));
    await user.click(await screen.findByRole("option", { name: /Asha Rao/ }));
  }

  it("registers then submits with the chosen employee and goes to the confirmation", async () => {
    const user = userEvent.setup();
    mount();
    await chooseAsha(user);
    await fillLine(user);
    await user.click(screen.getByRole("button", { name: "Submit expense" }));
    await waitFor(() =>
      expect(window.location.pathname).toBe("/app/tools/expense/claim-77/submitted"),
    );
    expect(commandCalls("expenses.claim.register")[0]!.body!.payload).toMatchObject({
      employee_party_id: "emp-1",
      book_id: "book-1",
      currency: "INR",
    });
    expect(commandCalls("expenses.claim.submit")[0]!.body!.payload).toMatchObject({
      claim_id: "claim-77",
      policy_set_name: "default",
    });
  });

  it("shows a policy denial inline and does not go to the confirmation", async () => {
    const user = userEvent.setup();
    submitState = "DENIED";
    mount();
    await chooseAsha(user);
    await fillLine(user);
    await user.click(screen.getByRole("button", { name: "Submit expense" }));
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Your approval rules didn't allow this claim to be submitted.");
    expect(alert).toHaveTextContent("saved as a draft");
    expect(window.location.pathname).toBe("/app/tools/expense");
    // Trying again submits the saved draft; it does not register a second claim.
    submitState = "SUCCEEDED";
    await user.click(screen.getByRole("button", { name: "Submit expense" }));
    await waitFor(() =>
      expect(window.location.pathname).toBe("/app/tools/expense/claim-77/submitted"),
    );
    expect(commandCalls("expenses.claim.register")).toHaveLength(1);
    expect(commandCalls("expenses.claim.submit")).toHaveLength(2);
  });
});
