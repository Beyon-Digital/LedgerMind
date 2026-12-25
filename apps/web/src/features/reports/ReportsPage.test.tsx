import { readFileSync } from "node:fs";
import { resolve } from "node:path";

import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

import { ApiError, configureClientEnvironment, resetClientEnvironment } from "@finops/api-client";

import { clearWorkspace, resolveActiveWorkspace } from "../../lib/active-workspace";
import * as files from "../../lib/save-file";
import { ReportsPage } from "./ReportsPage";
import { exportRefusal } from "./words";

const TENANT = "reports-tenant";
const READS = "/api/v2/finance/reads";

const json = (data: unknown, status = 200) =>
  new Response(JSON.stringify(data), { status, headers: { "content-type": "application/json" } });
const ok = (data: unknown) => json({ ok: true, data });
const forbidden = () =>
  json({ error: { code: "FORBIDDEN", reason: "capability:report:export" } }, 403);

type Handler = (url: URL) => Response | Promise<Response>;
let handlers: Record<string, Handler>;
let calls: URL[];
let bodies: unknown[];
let client: QueryClient;

const PREFERENCES = {
  base_currency: "AUD",
  country: "AU",
  fiscal_year_start_month: 4,
  business_type: "service",
  version: 1,
  updated_at: "2026-10-01T00:00:00+00:00",
};

const section = (name: string, rows: [string, string, string][], total: string) => ({
  name,
  rows: rows.map(([account_number, account_name, net_balance]) => ({
    account_number,
    account_name,
    account_type: name,
    net_balance,
  })),
  total,
});

const INCOME = {
  revenue: section("REVENUE", [["4000", "Sales", "-1200.0500"]], "-1200.0500"),
  expenses: section("EXPENSES", [["6000", "Rent", "300.0000"]], "300.0000"),
  net_income: "900.0500",
};

beforeEach(() => {
  vi.useFakeTimers({ toFake: ["Date"] });
  vi.setSystemTime(new Date(2026, 10, 18, 12, 0, 0));
  clearWorkspace();
  resolveActiveWorkspace({
    tenant_mappings: [{ tenant_id: TENANT }],
    active_tenant_context: TENANT,
  });
  calls = [];
  bodies = [];
  handlers = {
    "/api/v1/preferences": () => json(PREFERENCES),
    "/api/v2/finance/capabilities": () => json({ scope: null }),
    [`${READS}/reporting/income_statement`]: () => ok(INCOME),
  };
  configureClientEnvironment({
    apiBaseUrl: "http://finance.test",
    getAccessToken: () => "test",
    getTenantId: () => TENANT,
    fetchImpl: vi.fn(async (input, init) => {
      const url = new URL(String(input));
      calls.push(url);
      if (typeof init?.body === "string") bodies.push(JSON.parse(init.body));
      const handler = handlers[url.pathname];
      if (!handler) throw new Error(`Unexpected transport call: ${url.pathname}`);
      return handler(url);
    }),
  });
  client = new QueryClient({
    defaultOptions: { queries: { retry: false, gcTime: 0 }, mutations: { retry: false } },
  });
});

afterEach(() => {
  cleanup();
  client.clear();
  clearWorkspace();
  resetClientEnvironment();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

const mount = () =>
  render(
    <QueryClientProvider client={client}>
      <ReportsPage />
    </QueryClientProvider>,
  );

const callsTo = (name: string) => calls.filter((u) => u.pathname === `${READS}/reporting/${name}`);
const lastCall = (name: string) => callsTo(name).at(-1)!;
const specOf = (url: URL) => JSON.parse(url.searchParams.get("spec") ?? "null");

async function choose(label: string, option: string) {
  const user = userEvent.setup({ advanceTimers: () => {} });
  await user.click(screen.getByRole("combobox", { name: label }));
  await user.click(await screen.findByRole("option", { name: option }));
  return user;
}

/** The report is picked from its tile. */
async function chooseReport(name: string) {
  const user = userEvent.setup();
  await user.click(screen.getByRole("radio", { name }));
}

it("sends the period to the statement and shows it in the subtitle", async () => {
  mount();
  expect(await screen.findByRole("table", { name: "Profit and loss" })).toBeInTheDocument();
  expect(screen.getByText("1 Nov 2026 to 30 Nov 2026")).toBeInTheDocument();
  expect(lastCall("income_statement").searchParams.get("start")).toBe("2026-11-01");
  expect(lastCall("income_statement").searchParams.get("end")).toBe("2026-11-30");
  // Money is rendered exactly as returned.
  expect(screen.getAllByText("-1,200.05")).toHaveLength(2);
  expect(screen.getByText("900.05")).toBeInTheDocument();
  // The book selector is gone: nothing can scope these reads to a book.
  expect(screen.queryByLabelText("Book")).not.toBeInTheDocument();
});

it("uses the workspace fiscal year start for the fiscal year preset", async () => {
  mount();
  await screen.findByRole("table", { name: "Profit and loss" });
  await choose("Period", "This fiscal year");
  await screen.findByText("1 Apr 2026 to 31 Mar 2027");
  await waitFor(() =>
    expect(lastCall("income_statement").searchParams.get("start")).toBe("2026-04-01"),
  );
  expect(lastCall("income_statement").searchParams.get("end")).toBe("2027-03-31");
});

it("runs a custom range and refuses an inverted one", async () => {
  mount();
  await screen.findByRole("table", { name: "Profit and loss" });
  await choose("Period", "Custom");
  const from = await screen.findByLabelText("From");
  const to = screen.getByLabelText("To");
  expect(from).toHaveValue("2026-11-01");
  expect(to).toHaveValue("2026-11-30");

  fireEvent.change(from, { target: { value: "2026-02-01" } });
  await waitFor(() =>
    expect(lastCall("income_statement").searchParams.get("start")).toBe("2026-02-01"),
  );
  expect(screen.getByText("1 Feb 2026 to 30 Nov 2026")).toBeInTheDocument();

  const before = callsTo("income_statement").length;
  fireEvent.change(from, { target: { value: "2026-12-15" } });
  expect(
    await screen.findByText("The start date must be on or before the end date."),
  ).toBeInTheDocument();
  expect(screen.getByText("Enter start and end dates")).toBeInTheDocument();
  expect(callsTo("income_statement")).toHaveLength(before);
});

it("sends the as-at date to the balance sheet", async () => {
  handlers[`${READS}/reporting/balance_sheet`] = () =>
    ok({
      as_of: "2026-11-18",
      assets: section("ASSETS", [["1000", "Cash", "500.0000"]], "500.0000"),
      liabilities: section("LIABILITIES", [], "0.0000"),
      equity: section("EQUITY", [["3000", "Capital", "500.0000"]], "500.0000"),
      liabilities_plus_equity: "500.0000",
      balanced: true,
    });
  mount();
  await chooseReport("Balance sheet");
  await screen.findByRole("table", { name: "Balance sheet" });
  expect(screen.getByText("As at 18 Nov 2026")).toBeInTheDocument();
  expect(lastCall("balance_sheet").searchParams.get("as_of")).toBe("2026-11-18");
  expect(screen.getByText("Assets equal liabilities plus equity.")).toBeInTheDocument();

  fireEvent.change(screen.getByLabelText("As at"), { target: { value: "2026-06-30" } });
  await waitFor(() =>
    expect(lastCall("balance_sheet").searchParams.get("as_of")).toBe("2026-06-30"),
  );
  expect(screen.getByText("As at 30 Jun 2026")).toBeInTheDocument();
});

it("shows receivables aging by bucket with party names and the server totals", async () => {
  handlers[`${READS}/reporting/ar_aging`] = () =>
    ok({
      as_of: "2026-11-18",
      bucket_labels: ["CURRENT", "1-30", "31-60", "61-90", "91+"],
      rows: [
        {
          open_item_id: "oi-1",
          party_id: "party-1",
          document_number: "INV-001",
          book_id: "book-1",
          currency: "AUD",
          original_amount: "1000.0000",
          allocated_as_of: "0.0000",
          residual_as_of: "1000.0000",
          due_date: "2026-10-30",
          days_overdue: 19,
          bucket: "1-30",
        },
      ],
      totals: [
        {
          currency: "AUD",
          item_count: 1,
          bucket_totals: ["0.0000", "1000.0000", "0.0000", "0.0000", "0.0000"],
          total: "1000.0000",
        },
      ],
      page: { count: 1, has_more: false, next_cursor: null },
    });
  handlers[`${READS}/commercial/search_parties`] = () =>
    ok({
      items: [{ party_id: "party-1", display_name: "Acme Pty Ltd", roles: ["CUSTOMER"] }],
      next_cursor: null,
    });
  mount();
  await chooseReport("Invoice aging");
  const table = await screen.findByRole("table", { name: "Invoice aging" });
  expect(within(table).getByText("Acme Pty Ltd")).toBeInTheDocument();
  expect(within(table).getByText("INV-001")).toBeInTheDocument();
  expect(within(table).getAllByText("A$1,000.00")).toHaveLength(2);
  for (const heading of ["Current", "1-30", "31-60", "61-90", "91+"]) {
    expect(within(table).getByRole("columnheader", { name: heading })).toBeInTheDocument();
  }
  const spec = specOf(lastCall("ar_aging"));
  expect(spec).toMatchObject({ as_of: "2026-11-18", limit: 200, cursor: null, party_id: null });
  expect(calls.find((u) => u.pathname.endsWith("/search_parties"))!.searchParams.get("role")).toBe(
    "CUSTOMER",
  );
});

it("asks for payables aging from the payables read", async () => {
  handlers[`${READS}/reporting/ap_aging`] = () =>
    ok({
      as_of: "2026-11-18",
      bucket_labels: ["CURRENT"],
      rows: [],
      totals: [],
      page: { count: 0, has_more: false, next_cursor: null },
    });
  handlers[`${READS}/commercial/search_parties`] = () => ok({ items: [], next_cursor: null });
  mount();
  await chooseReport("Bill aging");
  expect(await screen.findByText("No outstanding supplier bills")).toBeInTheDocument();
  expect(specOf(lastCall("ap_aging")).as_of).toBe("2026-11-18");
});

it("loads a customer statement for the chosen customer and period", async () => {
  handlers[`${READS}/commercial/search_parties`] = () =>
    ok({
      items: [
        { party_id: "party-1", display_name: "Acme Pty Ltd", email: "ap@acme.test", roles: [] },
        { party_id: "party-2", display_name: "Birch Co", email: null, roles: [] },
      ],
      next_cursor: null,
    });
  handlers[`${READS}/reporting/customer_statement`] = () =>
    ok({
      party_id: "party-2",
      from: "2026-11-01",
      to: "2026-11-30",
      statements: [
        {
          book_id: "book-1",
          currency: "AUD",
          opening_balance: "0.0000",
          closing_balance: "330.0000",
          line_count: 1,
          lines: [
            {
              accounting_date: "2026-11-04",
              kind: "DOCUMENT_ISSUED",
              amount: "330.0000",
              currency: "AUD",
              reference: "INV-77",
            },
          ],
          has_more: false,
        },
      ],
      page: { has_more: false, next_cursor: null },
    });
  mount();
  await chooseReport("Customer statement");
  expect(screen.getByText("No customer selected")).toBeInTheDocument();
  expect(callsTo("customer_statement")).toHaveLength(0);

  const user = userEvent.setup({ advanceTimers: () => {} });
  await user.click(screen.getByRole("combobox", { name: "Customer" }));
  await user.click(await screen.findByText("Birch Co"));

  const table = await screen.findByRole("table", { name: "Customer statement" });
  expect(within(table).getByText("INV-77")).toBeInTheDocument();
  expect(within(table).getByText("Closing balance")).toBeInTheDocument();
  expect(within(table).getAllByText("A$330.00")).toHaveLength(2);
  expect(screen.getByText("Birch Co, 1 Nov 2026 to 30 Nov 2026")).toBeInTheDocument();
  expect(specOf(lastCall("customer_statement"))).toMatchObject({
    party_id: "party-2",
    from: "2026-11-01",
    to: "2026-11-30",
    limit: 200,
    cursor: null,
  });
  // The picker searched customers only.
  expect(calls.find((u) => u.pathname.endsWith("/search_parties"))!.searchParams.get("role")).toBe(
    "CUSTOMER",
  );
});

it("searches vendors for a vendor statement and clears the party when the report changes", async () => {
  handlers[`${READS}/commercial/search_parties`] = () =>
    ok({
      items: [{ party_id: "party-9", display_name: "Fenwick Supplies", roles: [] }],
      next_cursor: null,
    });
  handlers[`${READS}/reporting/vendor_statement`] = () =>
    ok({
      party_id: "party-9",
      from: "2026-11-01",
      to: "2026-11-30",
      statements: [],
      page: { has_more: false, next_cursor: null },
    });
  mount();
  await chooseReport("Vendor statement");
  const user = userEvent.setup({ advanceTimers: () => {} });
  await user.click(screen.getByRole("combobox", { name: "Vendor" }));
  await user.click(await screen.findByText("Fenwick Supplies"));
  expect(await screen.findByText("No vendor activity")).toBeInTheDocument();
  expect(calls.find((u) => u.pathname.endsWith("/search_parties"))!.searchParams.get("role")).toBe(
    "VENDOR",
  );

  await chooseReport("Customer statement");
  expect(screen.getByText("No customer selected")).toBeInTheDocument();
});

it("shows a skeleton while loading", async () => {
  let release!: () => void;
  handlers[`${READS}/reporting/income_statement`] = () =>
    new Promise<Response>((resolve) => {
      release = () => resolve(ok(INCOME));
    });
  mount();
  expect(await screen.findByRole("status")).toHaveTextContent("Loading report");
  expect(screen.getAllByTestId("report-skeleton-row").length).toBeGreaterThan(0);
  expect(screen.getByRole("button", { name: "Export CSV" })).toBeDisabled();
  await waitFor(() => expect(release).toBeTypeOf("function"));
  release();
  await screen.findByRole("table", { name: "Profit and loss" });
  expect(screen.queryByRole("status")).not.toBeInTheDocument();
});

it("shows a short empty state", async () => {
  handlers[`${READS}/reporting/income_statement`] = () =>
    ok({
      revenue: section("REVENUE", [], "0.0000"),
      expenses: section("EXPENSES", [], "0.0000"),
      net_income: "0.0000",
    });
  mount();
  expect(await screen.findByText("Nothing posted this period")).toBeInTheDocument();
  expect(screen.queryByRole("table")).not.toBeInTheDocument();
});

it("shows an inline error with a retry that recovers", async () => {
  let attempts = 0;
  handlers[`${READS}/reporting/income_statement`] = () => {
    attempts += 1;
    return attempts === 1
      ? json({ error: { code: "DEPENDENCY_UNAVAILABLE", reason: "ledger is busy" } }, 503)
      : ok(INCOME);
  };
  mount();
  const alert = await screen.findByRole("alert");
  expect(alert).toHaveTextContent("Could not load this report. ledger is busy");
  expect(alert).not.toHaveTextContent("DEPENDENCY_UNAVAILABLE");
  expect(alert).not.toHaveTextContent("503");
  fireEvent.click(within(alert).getByRole("button", { name: "Try again" }));
  await screen.findByRole("table", { name: "Profit and loss" });
  expect(attempts).toBe(2);
});

it("says so plainly when the person lacks the capability", async () => {
  handlers[`${READS}/reporting/income_statement`] = () => forbidden();
  mount();
  expect(await screen.findByText("You don't have access to this report.")).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Try again" })).not.toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Export CSV" })).toBeDisabled();
});

it("shows the no-access message for the spec reads too", async () => {
  handlers[`${READS}/commercial/search_parties`] = () => ok({ items: [], next_cursor: null });
  handlers[`${READS}/reporting/ar_aging`] = () => forbidden();
  mount();
  await chooseReport("Invoice aging");
  expect(await screen.findByText("You don't have access to this report.")).toBeInTheDocument();
});

/** The file the server made, as the browser was asked to save it. */
function watchSaves() {
  const saved: string[] = [];
  vi.spyOn(files, "saveFile").mockImplementation((name) => {
    saved.push(name);
  });
  return saved;
}
const fileNamed = (name: string) =>
  new Response("x", { headers: { "content-disposition": `attachment; filename="${name}"` } });

it("saves the file the server makes for exactly what is on screen, and prints", async () => {
  const saved = watchSaves();
  handlers[`${READS}/reporting/export`] = (url) =>
    fileNamed(`profit-and-loss.${url.searchParams.get("format")}`);
  const print = vi.spyOn(window, "print").mockImplementation(() => {});
  mount();
  await screen.findByRole("table", { name: "Profit and loss" });
  fireEvent.click(screen.getByRole("button", { name: "Export CSV" }));
  await waitFor(() => expect(saved).toEqual(["profit-and-loss.csv"]));
  fireEvent.click(screen.getByRole("button", { name: "Export PDF" }));
  await waitFor(() => expect(saved).toEqual(["profit-and-loss.csv", "profit-and-loss.pdf"]));
  expect(Object.fromEntries(lastCall("export").searchParams)).toEqual({
    report: "income_statement",
    start: "2026-11-01",
    end: "2026-11-30",
    format: "pdf",
  });
  fireEvent.click(screen.getByRole("button", { name: "Print" }));
  expect(print).toHaveBeenCalledTimes(1);
});

it("offers a CSV when the PDF cannot draw a name, and forgets it on another report", async () => {
  const saved = watchSaves();
  handlers[`${READS}/reporting/balance_sheet`] = () => ok({});
  handlers[`${READS}/reporting/export`] = (url) =>
    url.searchParams.get("format") === "pdf"
      ? json({ error: { code: "FORBIDDEN", reason: "unsupported_glyphs:\u0906" } }, 403)
      : fileNamed("profit-and-loss.csv");
  mount();
  await screen.findByRole("table", { name: "Profit and loss" });
  fireEvent.click(screen.getByRole("button", { name: "Export PDF" }));
  const alert = await screen.findByRole("alert");
  expect(alert).toHaveTextContent(
    "A name in this report uses letters the PDF can’t draw. A CSV can hold them.",
  );
  fireEvent.click(within(alert).getByRole("button", { name: "Export CSV" }));
  await waitFor(() => expect(saved).toEqual(["profit-and-loss.csv"]));
  expect(screen.queryByRole("alert")).toBeNull();
});

it("says how to make a file that is too large, and who may not export", () => {
  const error = (reason: string) => new ApiError(403, "forbidden", reason, "FORBIDDEN");
  expect(exportRefusal(error("export_too_large:max:10000"))).toBe(
    "This report has more than 10,000 rows. Choose a shorter period.",
  );
  expect(exportRefusal(error("nothing_to_export"))).toMatch(/nothing in this report/);
  expect(exportRefusal(error("capability:report:export"))).toBe(
    "Your role here can’t export reports.",
  );
});

const CASH_FLOW = JSON.parse(
  readFileSync(
    resolve(process.cwd(), "../core/tests/fixtures/report_tables/cash_flow.json"),
    "utf8",
  ),
).pages[0];

it("draws the cash flow, says its basis, and moves an account nobody placed", async () => {
  let sent: unknown = null;
  handlers["/api/v2/finance/capabilities"] = () =>
    json({ scope: { role: "FINANCE_MANAGER", granted_capabilities: ["period:close"] } });
  handlers[`${READS}/reporting/cash_flow`] = () =>
    ok({
      ...CASH_FLOW,
      reconciles: false,
      defaulted_accounts: [
        {
          account_id: "a-1500",
          account_number: "1500",
          account_name: "Machine",
          cash_class: "INVESTING",
          source: "OTHER_BALANCE",
        },
      ],
    });
  handlers["/api/v2/finance/commands/reporting.cash_flow.classify"] = () =>
    json({ receipt: { state: "SUCCEEDED", result: {} }, effects: [] });
  mount();
  await chooseReport("Cash flow");
  expect(await screen.findByRole("table", { name: "Cash flow" })).toBeInTheDocument();
  expect(screen.getByText("By accounting date, in the books’ currency")).toBeInTheDocument();
  expect(screen.getByRole("alert")).toHaveTextContent("These books do not balance");
  expect(screen.getByText("Investing activities · Nothing says otherwise")).toBeInTheDocument();

  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "Move 1500 Machine" }));
  const dialog = within(await screen.findByRole("dialog", { name: "1500 Machine" }));
  expect(dialog.getByText("This changes every period, past ones too.")).toBeVisible();
  await user.click(dialog.getByRole("combobox", { name: "Shown under" }));
  await user.click(await screen.findByRole("option", { name: "Operating activities" }));
  handlers["/api/v2/finance/commands/reporting.cash_flow.classify"] = () => {
    sent = bodies.at(-1);
    return json({ receipt: { state: "SUCCEEDED", result: {} }, effects: [] });
  };
  await user.click(dialog.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(sent).toMatchObject({ payload: { account_id: "a-1500", cash_class: "OPERATING" } });
});

const BUDGET = JSON.parse(
  readFileSync(
    resolve(process.cwd(), "../core/tests/fixtures/report_tables/budget_vs_actual.json"),
    "utf8",
  ),
).pages[0];

it("compares the budget in force with the books, over the periods chosen", async () => {
  const summary = (over: object) => ({
    budget_id: "b-old",
    name: "Old plan",
    fiscal_year: "FY25",
    status: "RETIRED",
    ...over,
  });
  handlers[`${READS}/reporting/list_budgets`] = () =>
    ok({
      items: [
        summary({}),
        summary({ budget_id: "b-1", name: "Plan", fiscal_year: "FY26", status: "ACTIVE" }),
      ],
    });
  handlers[`${READS}/reporting/budget_vs_actual`] = () => ok({ ...BUDGET, budget_id: "b-1" });
  handlers[`${READS}/reporting/get_budget`] = () =>
    ok({
      periods: [
        { start: "2026-04-01", end: "2026-04-30" },
        { start: "2026-05-01", end: "2026-05-31" },
      ],
    });
  handlers[`${READS}/reporting/export`] = () => fileNamed("budget.csv");
  const saved = watchSaves();
  mount();
  await chooseReport("Budget against actual");
  expect(await screen.findByRole("table", { name: "Budget against actual" })).toBeInTheDocument();
  expect(lastCall("budget_vs_actual").searchParams.get("budget_id")).toBe("b-1");
  expect(screen.getAllByText(/^(Favourable|Unfavourable|On budget)$/).length).toBeGreaterThan(0);
  await choose("From", "May 2026");
  await waitFor(() =>
    expect(lastCall("budget_vs_actual").searchParams.get("from_period")).toBe("2"),
  );
  await waitFor(() => expect(screen.getByRole("button", { name: "Export CSV" })).toBeEnabled());
  fireEvent.click(screen.getByRole("button", { name: "Export CSV" }));
  await waitFor(() => expect(saved).toEqual(["budget.csv"]));
  expect(Object.fromEntries(lastCall("export").searchParams)).toEqual({
    report: "budget_vs_actual",
    budget_id: "b-1",
    from_period: "2",
    format: "csv",
  });
});

it("says the statements still go by posting time, which cash flow does not", async () => {
  mount();
  await screen.findByRole("table", { name: "Profit and loss" });
  expect(screen.getByText("By posting time, in the currency of each entry")).toBeInTheDocument();
});

it("compares the control accounts for the primary book", async () => {
  handlers[`${READS}/context/active_primary_book`] = () => ok("book-1");
  handlers[`${READS}/reporting/control_tie_out`] = () =>
    ok({
      book_id: "book-1",
      as_of: "2026-11-18",
      rows: [
        {
          side: "AR",
          currency: "AUD",
          account_id: "acc-1",
          account_number: "1100",
          gl_balance: "100.0000",
          subledger_residual: "100.0000",
          settlement_held: "0.0000",
          expected: "100.0000",
          difference: "0.0000",
        },
      ],
      gaps: [],
    });
  mount();
  await chooseReport("Reconciliation report");
  const table = await screen.findByRole("table", { name: "Reconciliation report" });
  expect(within(table).getByText("Invoices")).toBeInTheDocument();
  expect(within(table).getByText("Ties out")).toBeInTheDocument();
  expect(specOf(lastCall("control_tie_out"))).toMatchObject({
    as_of: "2026-11-18",
    book_id: "book-1",
  });
});
