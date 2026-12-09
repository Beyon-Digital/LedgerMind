import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { configureClientEnvironment, resetClientEnvironment } from "@finops/api-client";

import { clearWorkspace, resolveActiveWorkspace } from "../../lib/active-workspace";
import { suiteKeys } from "../suite/api";
import { BankingPage } from "./BankingPage";
import { OpenAccountDialog, isLastFour, maskedReference } from "./BankAccounts";

const TENANT = "bank-accounts-tenant";
const json = (data: unknown) =>
  new Response(JSON.stringify(data), {
    status: 200,
    headers: { "content-type": "application/json" },
  });

let client: QueryClient;
let commands: { operation: string; payload: Record<string, unknown> }[];
let accountList: unknown[];
let openResult: unknown;

function transport() {
  configureClientEnvironment({
    apiBaseUrl: "http://finance.test",
    getAccessToken: () => "test",
    getTenantId: () => TENANT,
    fetchImpl: vi.fn(async (input, init = {}) => {
      const path = new URL(String(input)).pathname;
      if (path.endsWith("/context/active_primary_book")) return json({ ok: true, data: null });
      if (path === "/api/v1/preferences")
        return json({ base_currency: "INR", country: "IN", fiscal_year_start_month: 4 });
      if (path.endsWith("/reads/banking/list_accounts"))
        return json({ ok: true, data: { items: accountList, next_cursor: null } });
      if (path.endsWith("/reads/core/search_accounts"))
        return json({
          ok: true,
          data: {
            items: [
              {
                id: "ledger-1",
                account_number: "1010",
                account_name: "Operating bank",
                account_type: "ASSET",
                is_active: true,
              },
            ],
            next_cursor: null,
          },
        });
      if (path.endsWith("/commands/banking.account.open")) {
        const body = JSON.parse(String(init.body)) as { payload: Record<string, unknown> };
        commands.push({ operation: "banking.account.open", payload: body.payload });
        return json(openResult);
      }
      return json({});
    }),
  });
}

function wrap(node: React.ReactNode) {
  return <QueryClientProvider client={client}>{node}</QueryClientProvider>;
}

beforeEach(() => {
  clearWorkspace();
  resolveActiveWorkspace({
    tenant_mappings: [{ tenant_id: TENANT }],
    active_tenant_context: TENANT,
  });
  commands = [];
  accountList = [];
  openResult = {
    receipt: { state: "SUCCEEDED", result: { bank_account_id: "bank-new" } },
    effects: [],
  };
  client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  transport();
});

afterEach(() => {
  cleanup();
  client.clear();
  clearWorkspace();
  resetClientEnvironment();
  vi.restoreAllMocks();
});

describe("masked reference", () => {
  it("only ever builds ****NNNN from four digits", () => {
    expect(maskedReference("1234")).toBe("****1234");
    expect(isLastFour("1234")).toBe(true);
    expect(isLastFour("123")).toBe(false);
    expect(isLastFour("12345")).toBe(false);
    expect(isLastFour("12a4")).toBe(false);
  });
});

async function fillValidForm(user: ReturnType<typeof userEvent.setup>) {
  const dialog = await screen.findByRole("dialog", { name: "Open a bank account" });
  await user.type(within(dialog).getByLabelText(/Display name/), "Operating account");
  await user.click(within(dialog).getByRole("button", { name: "More details" }));
  await user.type(within(dialog).getByLabelText("Institution"), "First Bank");
  // The currency starts on the workspace base currency.
  await waitFor(() =>
    expect(within(dialog).getByRole("combobox", { name: /Currency/ })).toHaveTextContent("INR"),
  );
  await user.type(within(dialog).getByLabelText(/Last four digits of the account/), "12ab345");
  await user.click(within(dialog).getByRole("combobox", { name: /Ledger account/ }));
  await user.click(await screen.findByText("1010 Operating bank"));
  return dialog;
}

describe("OpenAccountDialog", () => {
  it("sends only the masked reference and refreshes the bank accounts", async () => {
    const user = userEvent.setup();
    const onOpenChange = vi.fn();
    const invalidate = vi.spyOn(client, "invalidateQueries");
    render(wrap(<OpenAccountDialog open onOpenChange={onOpenChange} />));
    const dialog = await fillValidForm(user);
    // Non-digits are dropped and the field stops at four digits.
    expect(within(dialog).getByLabelText(/Last four digits of the account/)).toHaveValue("1234");

    await user.click(within(dialog).getByRole("button", { name: "Open account" }));

    await waitFor(() => expect(commands).toHaveLength(1));
    const { payload } = commands[0]!;
    expect(payload).toMatchObject({
      display_name: "Operating account",
      institution: "First Bank",
      currency: "INR",
      external_ref_masked: "****1234",
      connector: "CSV",
      posting_role: "LEDGER",
      ledger_account_id: "ledger-1",
    });
    expect(JSON.stringify(payload)).not.toMatch(/12ab|12345/);
    await waitFor(() => expect(onOpenChange).toHaveBeenCalledWith(false));
    expect(invalidate).toHaveBeenCalledWith({ queryKey: suiteKeys.bankAccounts() });
  });

  it("shows the server's reason inline and stays open when the command is denied", async () => {
    openResult = {
      receipt: { state: "DENIED", error_reason: "That account name is already in use." },
      effects: [],
    };
    const user = userEvent.setup();
    const onOpenChange = vi.fn();
    const invalidate = vi.spyOn(client, "invalidateQueries");
    render(wrap(<OpenAccountDialog open onOpenChange={onOpenChange} />));
    const dialog = await fillValidForm(user);

    await user.click(within(dialog).getByRole("button", { name: "Open account" }));

    expect(await within(dialog).findByRole("alert")).toHaveTextContent(
      "That account name is already in use.",
    );
    expect(onOpenChange).not.toHaveBeenCalledWith(false);
    expect(invalidate).not.toHaveBeenCalledWith({ queryKey: suiteKeys.bankAccounts() });
    expect(screen.getByRole("dialog", { name: "Open a bank account" })).toBeInTheDocument();
  });

  it("explains what is missing and sends nothing", async () => {
    const user = userEvent.setup();
    render(wrap(<OpenAccountDialog open onOpenChange={() => undefined} />));
    const dialog = await screen.findByRole("dialog", { name: "Open a bank account" });
    await user.type(within(dialog).getByLabelText(/Last four digits of the account/), "12");

    await user.click(within(dialog).getByRole("button", { name: "Open account" }));

    expect(await within(dialog).findByText("Enter a name for this account.")).toBeInTheDocument();
    expect(
      within(dialog).getByText("Enter the last four digits of the account."),
    ).toBeInTheDocument();
    expect(
      within(dialog).getByText("Choose the ledger account this bank account posts to."),
    ).toBeInTheDocument();
    expect(commands).toHaveLength(0);
  });
});

const account = (id: string, name: string) => ({
  bank_account_id: id,
  account_key: id,
  display_name: name,
  institution: "First Bank",
  currency: "INR",
  external_ref_masked: "****1234",
  connector: "CSV",
  posting_role: "LEDGER",
  ledger_account_id: "ledger-1",
  status: "ACTIVE",
  row_version: 1,
});

describe("starting a matching session", () => {
  beforeEach(() => window.history.replaceState({}, "", "/app/money/bank?view=reconcile"));
  afterEach(() => window.history.replaceState({}, "", "/"));

  it("asks for the statement straight away when there is only one account", async () => {
    const user = userEvent.setup();
    accountList = [account("bank-1", "Operating account")];
    render(wrap(<BankingPage />));

    expect(await screen.findByLabelText(/^Statement start/)).toBeInTheDocument();
    expect(screen.queryByLabelText(/^Bank account$|^Bank account \*/)).not.toBeInTheDocument();
    expect(screen.getByLabelText(/^Opening balance/)).toBeInTheDocument();
    expect(screen.getByLabelText(/^Closing balance/)).toBeInTheDocument();
    // The reference is optional, so it waits behind "More details".
    expect(screen.queryByLabelText(/^Statement reference/)).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "More details" }));
    expect(screen.getByLabelText(/^Statement reference/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Start matching session" })).toBeDisabled();
  });

  it("shows the statement fields only once one of several accounts is chosen", async () => {
    const user = userEvent.setup();
    accountList = [account("bank-1", "Operating account"), account("bank-2", "Savings account")];
    render(wrap(<BankingPage />));

    const chooser = await screen.findByLabelText(/^Bank account$|^Bank account \*/);
    expect(screen.queryByLabelText(/^Statement start/)).not.toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: "Start matching session" }),
    ).not.toBeInTheDocument();
    await user.selectOptions(chooser, "bank-2");
    expect(screen.getByLabelText(/^Statement start/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Start matching session" })).toBeInTheDocument();
  });
});

describe("BankingPage accounts", () => {
  it("offers one action, Open account, when nothing is registered", async () => {
    const user = userEvent.setup();
    render(wrap(<BankingPage />));

    expect(await screen.findByText("No bank accounts yet")).toBeInTheDocument();
    expect(screen.getAllByRole("button", { name: "Open account" })).toHaveLength(1);
    expect(screen.queryByRole("button", { name: "Import statement" })).not.toBeInTheDocument();
    expect(screen.queryByText(/chart of accounts/i)).not.toBeInTheDocument();
    // Nothing to match against yet: no matching form, no empty heading, no zero counters.
    expect(screen.queryByText("To review")).not.toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "Bank accounts" })).not.toBeInTheDocument();
    expect(screen.queryByText("Documents")).not.toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Open account" }));
    expect(await screen.findByRole("dialog", { name: "Open a bank account" })).toBeInTheDocument();
  });

  it("lists registered accounts with a status badge and enables import", async () => {
    accountList = [
      {
        bank_account_id: "bank-1",
        account_key: "operating",
        display_name: "Operating account",
        institution: "First Bank",
        currency: "INR",
        external_ref_masked: "****1234",
        connector: "CSV",
        posting_role: "LEDGER",
        ledger_account_id: "ledger-1",
        status: "ACTIVE",
        row_version: 1,
      },
    ];
    render(wrap(<BankingPage />));

    expect(await screen.findByText("Operating account")).toBeInTheDocument();
    expect(screen.getByText(/First Bank · \*\*\*\*1234 · INR · CSV import/)).toBeInTheDocument();
    expect(screen.getByText("Active")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Import statement" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Open account" })).toBeInTheDocument();
  });
});
