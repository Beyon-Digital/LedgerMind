import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

import * as finance from "../../lib/finance";
import * as workbench from "../../lib/workbench";
import * as suite from "../suite/api";
import { TreasuryPage } from "./TreasuryPage";

const run = (id: string, as_of: string) =>
  ({
    forecast_run_id: id,
    kind: "BASELINE",
    as_of,
    horizon_weeks: 13,
    functional_currency: "INR",
    stale_sources: false,
  }) as unknown as workbench.ForecastRunRow;

const bank = (id: string, name: string) =>
  ({
    bank_account_id: id,
    display_name: name,
    currency: "INR",
    posting_role: "LEDGER",
    ledger_account_id: `ledger-${id}`,
    clearing_account_id: null,
    status: "ACTIVE",
  }) as unknown as suite.BankAccount;
const counted = (over: Partial<workbench.TreasuryAccountRow> = {}) =>
  ({
    cash_account_id: "cash-1",
    cash_key: "Everyday",
    account_id: "ledger-b1",
    bank_account_id: "b1",
    role: "OPERATING_CASH",
    currency: "INR",
    restricted_amount: "0.0000",
    restricted_reason: null,
    status: "ACTIVE",
    ...over,
  }) as unknown as workbench.TreasuryAccountRow;
const succeeded = { receipt: { state: "SUCCEEDED", result: {} } } as never;

function page() {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  render(
    <QueryClientProvider client={client}>
      <TreasuryPage />
    </QueryClientProvider>,
  );
  return userEvent.setup();
}

beforeEach(() => {
  vi.spyOn(workbench, "listCashAccounts").mockResolvedValue([]);
  vi.spyOn(suite, "listBankAccounts").mockResolvedValue([]);
  vi.spyOn(finance, "usePrimaryBook").mockReturnValue({
    data: "book-1",
    isLoading: false,
    error: null,
  } as unknown as ReturnType<typeof finance.usePrimaryBook>);
  vi.spyOn(workbench, "listBookOptions").mockResolvedValue([]);
  // Never answers: the position tiles are not what is tested here.
  vi.spyOn(workbench, "getCashPositions").mockReturnValue(new Promise(() => undefined));
  vi.spyOn(workbench, "listForecastRuns").mockResolvedValue([
    run("newest", "2026-10-08"),
    run("older", "2026-10-01"),
  ]);
  vi.spyOn(workbench, "getForecast").mockResolvedValue({
    ...run("newest", "2026-10-08"),
    lines: [],
    manifest: null,
  });
  vi.spyOn(workbench, "listTreasurySuggestions").mockResolvedValue([]);
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

it("shows the newest forecast first, with the rest behind tabs", async () => {
  const user = page();
  expect(await screen.findByText(/As of Oct 8, 2026/)).toBeInTheDocument();
  expect(workbench.listForecastRuns).toHaveBeenCalledWith("book-1", 20, expect.anything());
  expect(workbench.getForecast).toHaveBeenCalledWith("newest", expect.anything());
  expect(workbench.listTreasurySuggestions).not.toHaveBeenCalled();

  await user.click(screen.getByRole("tab", { name: "Past forecasts" }));
  await user.click(await screen.findByRole("button", { name: /Oct 1, 2026/ }));
  expect(workbench.getForecast).toHaveBeenCalledWith("older", expect.anything());

  await user.click(screen.getByRole("tab", { name: "Suggestions" }));
  expect(await screen.findByText("No suggestions")).toBeInTheDocument();
});

it("counts the workspace's bank accounts as cash, leaving out the ones unticked", async () => {
  vi.spyOn(suite, "listBankAccounts").mockResolvedValue([
    bank("b1", "Everyday"),
    bank("b2", "Payroll"),
    bank("b3", "Savings"),
  ]);
  vi.mocked(workbench.listCashAccounts).mockResolvedValue([counted()]);
  const declare = vi.spyOn(workbench, "declareCashAccount").mockResolvedValue(succeeded);
  const user = page();
  await user.click(await screen.findByRole("button", { name: "Count bank accounts" }));
  const dialog = await screen.findByRole("dialog", { name: "Count as cash" });
  // The one already counted is not offered.
  expect(within(dialog).queryByRole("checkbox", { name: "Everyday" })).toBeNull();
  await user.click(within(dialog).getByRole("checkbox", { name: "Savings" }));
  await user.click(within(dialog).getByRole("button", { name: "Count" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(declare).toHaveBeenCalledTimes(1);
  expect(declare).toHaveBeenCalledWith(
    "book-1",
    expect.objectContaining({
      cash_key: "Payroll",
      account_id: "ledger-b2",
      bank_account_id: "b2",
      role: "OPERATING_CASH",
      status: "ACTIVE",
    }),
    expect.any(String),
  );
});

it("records each account once when a later one is refused and tried again", async () => {
  vi.spyOn(suite, "listBankAccounts").mockResolvedValue([
    bank("b1", "Everyday"),
    bank("b2", "Payroll"),
  ]);
  const declare = vi
    .spyOn(workbench, "declareCashAccount")
    .mockResolvedValueOnce(succeeded)
    .mockRejectedValueOnce(new Error("account_double_declared:x"))
    .mockResolvedValue(succeeded);
  const user = page();
  await user.click(await screen.findByRole("button", { name: "Count bank accounts" }));
  const dialog = await screen.findByRole("dialog");
  await user.click(within(dialog).getByRole("button", { name: "Count" }));
  expect(await within(dialog).findByText(/already counted/)).toBeInTheDocument();
  await user.click(within(dialog).getByRole("button", { name: "Count" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(declare.mock.calls.map(([, input]) => input.cash_key)).toEqual([
    "Everyday",
    "Payroll",
    "Payroll",
  ]);
});

it("holds an amount back, and stops counting without keeping what was typed", async () => {
  vi.mocked(workbench.listCashAccounts).mockResolvedValue([counted()]);
  const declare = vi.spyOn(workbench, "declareCashAccount").mockResolvedValue(succeeded);
  const user = page();
  await user.click(await screen.findByRole("tab", { name: "Accounts" }));
  await user.click(await screen.findByRole("button", { name: /Everyday/ }));
  await user.type(await screen.findByLabelText(/Held back/), "lots");
  await user.click(screen.getByRole("button", { name: "Save" }));
  expect(await screen.findByText(/Enter an amount/)).toBeInTheDocument();
  expect(declare).not.toHaveBeenCalled();
  await user.clear(screen.getByLabelText(/Held back/));
  await user.type(screen.getByLabelText(/Held back/), "5000");
  await user.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(declare.mock.lastCall?.[1]).toMatchObject({
    restricted_amount: "5000",
    status: "ACTIVE",
  });

  await user.click(await screen.findByRole("button", { name: /Everyday/ }));
  await user.type(await screen.findByLabelText(/Held back/), "9");
  await user.click(screen.getByRole("button", { name: "Stop counting" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(declare.mock.lastCall?.[1]).toMatchObject({
    restricted_amount: "0.0000",
    status: "SUSPENDED",
  });
});

it("runs a forecast and shows it", async () => {
  const runForecast = vi.spyOn(workbench, "runForecast").mockResolvedValue(succeeded);
  const user = page();
  await screen.findByText(/As of Oct 8, 2026/);
  await user.click(screen.getByRole("button", { name: "Run forecast" }));
  await waitFor(() => expect(workbench.listForecastRuns).toHaveBeenCalledTimes(2));
  expect(runForecast).toHaveBeenCalledWith(
    "book-1",
    expect.stringMatching(/^\d{4}-\d{2}-\d{2}$/),
    expect.any(String),
  );
});

it("says why a forecast was refused", async () => {
  vi.spyOn(workbench, "runForecast").mockRejectedValue(new Error("capability:report:export"));
  const user = page();
  await user.click(await screen.findByRole("button", { name: "Run forecast" }));
  expect(await screen.findByText("You do not have permission to do this.")).toBeInTheDocument();
});

it("shows a forecast one week to a row", async () => {
  const line = (week_index: number, measure: string, amount: string) => ({
    week_index,
    week_start: week_index ? "2026-10-09" : "2026-10-08",
    week_end: week_index ? "2026-10-18" : "2026-10-08",
    measure,
    amount,
  });
  vi.mocked(workbench.getForecast).mockResolvedValue({
    ...run("newest", "2026-10-08"),
    lines: [
      line(0, "PROJECTED_CLOSE", "525520.0000"),
      line(1, "SCHEDULED_OUT", "-100.0000"),
      line(1, "EXPECTED_OUT", "-34900.0000"),
      line(1, "PROJECTED_CLOSE", "490520.0000"),
    ],
    manifest: null,
  } as unknown as workbench.ForecastDetail);
  page();
  const table = await screen.findByRole("table", { name: "Forecast" });
  expect(within(table).getAllByRole("row")).toHaveLength(3);
  const week = within(table).getByRole("row", { name: /Oct 9 – Oct 18/ });
  expect(week).toHaveTextContent("35,000.00");
  expect(week).toHaveTextContent("4,90,520.00");
});
