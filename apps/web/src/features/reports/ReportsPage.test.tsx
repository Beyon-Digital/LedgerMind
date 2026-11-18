import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

import { configureClientEnvironment, resetClientEnvironment } from "@finops/api-client";

import { clearWorkspace, resolveActiveWorkspace } from "../../lib/active-workspace";
import { ReportsPage } from "./ReportsPage";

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
  handlers = {
    "/api/v1/preferences": () => json(PREFERENCES),
    [`${READS}/reporting/income_statement`]: () => ok(INCOME),
  };
  configureClientEnvironment({
    apiBaseUrl: "http://finance.test",
    getAccessToken: () => "test",
    getTenantId: () => TENANT,
    fetchImpl: vi.fn(async (input) => {
      const url = new URL(String(input));
      calls.push(url);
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

it("sends the period to the statement and shows it in the subtitle", async () => {
  mount();
  expect(await screen.findByRole("table", { name: "Profit and loss" })).toBeInTheDocument();
  expect(screen.getByText("1 Nov 2026 to 30 Nov 2026")).toBeInTheDocument();
  expect(lastCall("income_statement").searchParams.get("start")).toBe("2026-11-01");
  expect(lastCall("income_statement").searchParams.get("end")).toBe("2026-11-30");
  // Money is rendered exactly as returned.
  expect(screen.getAllByText("-1200.0500")).toHaveLength(2);
  expect(screen.getByText("900.0500")).toBeInTheDocument();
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
  expect(screen.getByText("Enter a start and an end date to see this report.")).toBeInTheDocument();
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
  await choose("Report", "Balance sheet");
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
  await choose("Report", "Receivables aging");
  const table = await screen.findByRole("table", { name: "Receivables aging" });
  expect(within(table).getByText("Acme Pty Ltd")).toBeInTheDocument();
  expect(within(table).getByText("INV-001")).toBeInTheDocument();
  expect(within(table).getAllByText("1000.0000")).toHaveLength(2);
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
  await choose("Report", "Payables aging");
  expect(
    await screen.findByText("No supplier bills are outstanding as at this date."),
  ).toBeInTheDocument();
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
  await choose("Report", "Customer statement");
  expect(screen.getByText("Choose a customer to see their statement.")).toBeInTheDocument();
  expect(callsTo("customer_statement")).toHaveLength(0);

  const user = userEvent.setup({ advanceTimers: () => {} });
  await user.click(screen.getByRole("combobox", { name: "Customer" }));
  await user.click(await screen.findByText("Birch Co"));

  const table = await screen.findByRole("table", { name: "Customer statement" });
  expect(within(table).getByText("INV-77")).toBeInTheDocument();
  expect(within(table).getByText("Closing balance")).toBeInTheDocument();
  expect(within(table).getAllByText("330.0000")).toHaveLength(2);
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
  await choose("Report", "Vendor statement");
  const user = userEvent.setup({ advanceTimers: () => {} });
  await user.click(screen.getByRole("combobox", { name: "Vendor" }));
  await user.click(await screen.findByText("Fenwick Supplies"));
  expect(
    await screen.findByText("This vendor has no activity in this period."),
  ).toBeInTheDocument();
  expect(calls.find((u) => u.pathname.endsWith("/search_parties"))!.searchParams.get("role")).toBe(
    "VENDOR",
  );

  await choose("Report", "Customer statement");
  expect(screen.getByText("Choose a customer to see their statement.")).toBeInTheDocument();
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

it("shows an empty state in one sentence", async () => {
  handlers[`${READS}/reporting/income_statement`] = () =>
    ok({
      revenue: section("REVENUE", [], "0.0000"),
      expenses: section("EXPENSES", [], "0.0000"),
      net_income: "0.0000",
    });
  mount();
  expect(await screen.findByText("Nothing was posted in this period.")).toBeInTheDocument();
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
  await choose("Report", "Receivables aging");
  expect(await screen.findByText("You don't have access to this report.")).toBeInTheDocument();
});

const stripBom = (text: string): string => (text.charCodeAt(0) === 0xfeff ? text.slice(1) : text);

async function readBlob(blob: Blob): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result));
    reader.onerror = () => reject(reader.error);
    reader.readAsText(blob);
  });
}

it("exports the rows on screen as CSV with exact amounts, and prints", async () => {
  handlers[`${READS}/reporting/income_statement`] = () =>
    ok({
      revenue: section("REVENUE", [["4000", '=Sales "core"', "-1200.0500"]], "-1200.0500"),
      expenses: section("EXPENSES", [["6000", "Rent", "300.0000"]], "300.0000"),
      net_income: "900.0500",
    });
  let blob: Blob | null = null;
  const createObjectURL = vi.fn((b: Blob) => {
    blob = b;
    return "blob:report";
  });
  Object.assign(URL, { createObjectURL, revokeObjectURL: vi.fn() });
  let downloadName = "";
  vi.spyOn(HTMLAnchorElement.prototype, "click").mockImplementation(function (
    this: HTMLAnchorElement,
  ) {
    downloadName = this.download;
  });
  const print = vi.spyOn(window, "print").mockImplementation(() => {});

  mount();
  await screen.findByRole("table", { name: "Profit and loss" });
  fireEvent.click(screen.getByRole("button", { name: "Export CSV" }));

  expect(downloadName).toBe("profit-and-loss_2026-11-01_to_2026-11-30.csv");
  const csv = stripBom(await readBlob(blob!));
  expect(csv).toBe(
    [
      '"Account","Name","Amount"',
      '"Revenue","",""',
      `"4000","'=Sales ""core""","-1200.0500"`,
      '"","Total revenue","-1200.0500"',
      '"Expenses","",""',
      '"6000","Rent","300.0000"',
      '"","Total expenses","300.0000"',
      '"","Net income","900.0500"',
      "",
    ].join("\r\n"),
  );

  fireEvent.click(screen.getByRole("button", { name: "Print" }));
  expect(print).toHaveBeenCalledTimes(1);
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
  await choose("Report", "Control tie-out");
  const table = await screen.findByRole("table", { name: "Control tie-out" });
  expect(within(table).getByText("Receivables")).toBeInTheDocument();
  expect(within(table).getByText("Ties out")).toBeInTheDocument();
  expect(specOf(lastCall("control_tie_out"))).toMatchObject({
    as_of: "2026-11-18",
    book_id: "book-1",
  });
});
