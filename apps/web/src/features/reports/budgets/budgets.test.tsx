import { cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { resetClientEnvironment } from "@finops/api-client";
import { toast } from "@finops/ui/primitives";

import { clearWorkspace } from "../../../lib/active-workspace";
import {
  data,
  done,
  json,
  mount,
  page,
  receipt,
  serve,
  type Call,
} from "../../lists/testTransport";
import { BudgetEditorPage } from "./BudgetEditorPage";
import { BudgetsPage } from "./BudgetsPage";
import { badAmount, carriedAcross, fiscalYears, toLines, typed, type GridRow } from "./model";

afterEach(() => {
  toast.clear();
  cleanup();
  clearWorkspace();
  resetClientEnvironment();
  vi.restoreAllMocks();
});

const period = (n: number) => ({
  id: `p-${n}`,
  fiscal_year_id: "fy-26",
  year_code: "FY26",
  book_id: "book-1",
  seq: n,
  name: `2026-0${n + 3}`,
  start_date: `2026-0${n + 3}-01`,
  end_date: n === 1 ? "2026-04-30" : "2026-05-31",
  state: "OPEN",
  version: 1,
  created_at: "",
});
const periods = [period(1), period(2)];
const gridPeriods = periods.map((p) => ({
  period_id: p.id,
  seq: p.seq,
  name: p.name,
  start: p.start_date,
  end: p.end_date,
}));
const rent = {
  account_id: "a-rent",
  account_number: "6000",
  account_name: "Rent",
  account_type: "EXPENSE",
  amounts: ["1000.0000", "1100.0000"],
  total: "2100.0000",
};
const totals = {
  revenue: { amounts: ["0.0000", "0.0000"], total: "0.0000" },
  expense: { amounts: ["1000.0000", "1100.0000"], total: "2100.0000" },
  net: { amounts: ["-1000.0000", "-1100.0000"], total: "-2100.0000" },
};
const summary = {
  budget_id: "b-1",
  name: "Plan",
  book_id: "book-1",
  fiscal_year_id: "fy-26",
  fiscal_year: "FY26",
  start_date: "2026-04-01",
  end_date: "2027-03-31",
  currency: "INR",
  status: "DRAFT",
  revision: 2,
  revised_at: "2026-12-01T00:00:00Z",
  revised_by_id: "u",
  created_at: "2026-11-01T00:00:00Z",
  revenue_total: "0.0000",
  expense_total: "2100.0000",
  net_total: "-2100.0000",
  account_count: 1,
};
const budget = {
  ...summary,
  latest_revision: 2,
  periods: gridPeriods,
  lines: [rent],
  totals,
  revisions: [
    { revision: 1, lines_digest: "x", created_at: "2026-11-01T00:00:00Z", created_by_id: "u" },
    { revision: 2, lines_digest: "y", created_at: "2026-12-01T00:00:00Z", created_by_id: "u" },
  ],
};

function world(handler: (call: Call) => Response | undefined = () => undefined, may = true) {
  return serve((call) => {
    const own = handler(call);
    if (own) return own;
    if (call.name === "/api/v2/finance/capabilities")
      return json({
        scope: { role: "X", granted_capabilities: may ? ["period:close"] : ["report:export"] },
      });
    if (call.name === "context/get_entity_profile") return data({ functional_currency: "INR" });
    if (/fiscal_periods/.test(call.name)) return page(periods);
    if (call.name === "reporting/list_budgets") return data({ items: [summary] });
    if (call.name === "reporting/get_budget")
      return data(
        call.url.searchParams.get("revision") === "1" ? { ...budget, revision: 1 } : budget,
      );
    if (call.name === "reporting/preview_budget")
      return data({ periods: gridPeriods, lines: [rent], totals });
    if (call.name === "core/search_accounts")
      return page(
        call.url.searchParams.get("account_type") === "EXPENSE"
          ? [{ id: "a-rent", account_number: "6000", account_name: "Rent", is_active: true }]
          : [],
      );
    return undefined;
  });
}

it("lists budgets with their year, state and net", async () => {
  world();
  mount(<BudgetsPage />);
  const link = await screen.findByRole("link", { name: /Plan/ });
  expect(link).toHaveAttribute("href", "/app/tools/reports/budgets/b-1");
  expect(link).toHaveTextContent("Draft");
  expect(link).toHaveTextContent("₹2,100.00");
});

it("makes a budget from accounts and amounts, with the server's totals", async () => {
  const server = world((call) =>
    call.name === "reporting.budget.create" ? done({ ...summary, budget_id: "b-9" }) : undefined,
  );
  const user = userEvent.setup();
  mount(<BudgetEditorPage budgetId={null} />);
  await user.click(await screen.findByRole("button", { name: "Save budget" }));
  expect(screen.getByText("Enter a name.")).toBeVisible();
  expect(screen.getByText("Add at least one account.")).toBeVisible();
  await user.type(screen.getByLabelText(/^Name/), "Plan");
  await user.click(screen.getByRole("combobox", { name: "Add an account" }));
  await user.click(await screen.findByRole("option", { name: /Rent/ }));
  fireEvent.change(screen.getByLabelText("6000 Rent, Apr 2026"), { target: { value: "1,000" } });
  await user.click(screen.getByRole("button", { name: "Copy the first amount across, 6000 Rent" }));
  expect(screen.getByLabelText("6000 Rent, May 2026")).toHaveValue("1,000");
  await waitFor(() => expect(screen.getAllByText("₹2,100.00").length).toBeGreaterThan(0));

  fireEvent.change(screen.getByLabelText("6000 Rent, May 2026"), { target: { value: "lots" } });
  await user.click(screen.getByRole("button", { name: "Save budget" }));
  expect(screen.getByRole("alert")).toHaveTextContent("Some amounts are not numbers.");
  expect(server.commands()).toHaveLength(0);
  fireEvent.change(screen.getByLabelText("6000 Rent, May 2026"), { target: { value: "" } });
  await user.click(screen.getByRole("button", { name: "Save budget" }));
  await waitFor(() => expect(window.location.pathname).toBe("/app/tools/reports/budgets/b-9"));
  expect(server.commands("reporting.budget.create")[0]!.body!.payload).toEqual({
    name: "Plan",
    fiscal_year_id: "fy-26",
    lines: [{ account_id: "a-rent", amounts: ["1000", "0"] }],
  });
});

it("saves a change as a new revision, and offers a reload when someone was first", async () => {
  let stale = true;
  const server = world((call) => {
    if (call.name !== "reporting.budget.revise") return undefined;
    return stale
      ? json({ error: { code: "VERSION_CONFLICT", reason: "stale" } }, 409)
      : done({ ...summary, revision: 3 });
  });
  const user = userEvent.setup();
  mount(<BudgetEditorPage budgetId="b-1" />);
  const box = await screen.findByLabelText("6000 Rent, Apr 2026");
  expect(box).toHaveValue("1000");
  expect(screen.getByRole("button", { name: "Save changes" })).toBeDisabled();
  await user.clear(box);
  await user.type(box, "900");
  await user.click(screen.getByRole("button", { name: "Save changes" }));
  const alert = await screen.findByRole("alert");
  expect(alert).toHaveTextContent("Someone saved this budget since you opened it.");
  await user.click(within(alert).getByRole("button", { name: "Reload" }));
  await waitFor(() => expect(screen.getByLabelText("6000 Rent, Apr 2026")).toHaveValue("1000"));
  stale = false;
  const again = screen.getByLabelText("6000 Rent, Apr 2026");
  await user.clear(again);
  await user.type(again, "900");
  await user.click(screen.getByRole("button", { name: "Save changes" }));
  await waitFor(() => expect(server.commands("reporting.budget.revise").length).toBe(2));
  expect(server.commands("reporting.budget.revise")[1]!.body!.payload).toEqual({
    budget_id: "b-1",
    expected_revision: 2,
    lines: [{ account_id: "a-rent", amounts: ["900", "1100"] }],
  });
});

it("asks before a budget is activated, and reads an earlier revision only", async () => {
  const server = world((call) =>
    call.name === "reporting.budget.set_status" ? done({ ...summary }) : undefined,
  );
  const user = userEvent.setup();
  mount(<BudgetEditorPage budgetId="b-1" />);
  await user.click(await screen.findByRole("button", { name: "Activate" }));
  const dialog = within(await screen.findByRole("dialog", { name: "Activate Plan?" }));
  await user.click(dialog.getByRole("button", { name: "Activate" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(server.commands("reporting.budget.set_status")[0]!.body!.payload).toEqual({
    budget_id: "b-1",
    expected_revision: 2,
    status: "ACTIVE",
  });
  await user.click(screen.getByRole("combobox", { name: "Revision" }));
  await user.click(await screen.findByRole("option", { name: /^1 · / }));
  expect(await screen.findByText(/An earlier revision/)).toBeVisible();
  await waitFor(() => expect(screen.queryByLabelText("6000 Rent, Apr 2026")).toBeNull());
  expect(screen.queryByRole("button", { name: "Save changes" })).toBeNull();
});

it("fills the grid from last year with a change, and says when there is no earlier year", async () => {
  let refuse = true;
  const server = world((call) => {
    if (call.name !== "reporting/budget_prefill") return undefined;
    return refuse
      ? json({ error: { code: "FORBIDDEN", reason: "no_prior_fiscal_year" } }, 403)
      : data({ periods: gridPeriods, lines: [rent], totals, from_fiscal_year: "FY25" });
  });
  const user = userEvent.setup();
  mount(<BudgetEditorPage budgetId={null} />);
  await user.click(await screen.findByRole("button", { name: "Start from last year" }));
  const dialog = within(await screen.findByRole("dialog", { name: "Start from last year" }));
  await user.type(dialog.getByLabelText("Change by (%)"), "5.5");
  await user.click(dialog.getByRole("button", { name: "Fill the grid" }));
  expect(await dialog.findByRole("alert")).toHaveTextContent(
    "There is no earlier year in these books to start from.",
  );
  refuse = false;
  await user.click(dialog.getByRole("button", { name: "Fill the grid" }));
  expect(await screen.findByLabelText("6000 Rent, Apr 2026")).toHaveValue("1000");
  expect(server.reads("reporting/budget_prefill")[0]!.url.searchParams.get("uplift")).toBe("5.5");
});

it("judges a CSV row by row before it fills anything", async () => {
  let good = false;
  const server = world((call) =>
    call.name === "reporting/preview_budget_import"
      ? data({
          file_problems: [],
          ignored_columns: ["Notes"],
          counts: { add: 1, invalid: good ? 0 : 1 },
          rows: good
            ? []
            : [
                {
                  row: 3,
                  account_number: "9999",
                  account_id: null,
                  account_name: null,
                  action: "invalid",
                  problem: "No such account.",
                },
              ],
          lines: [{ account_id: "a-rent", amounts: ["1000", "1100"] }],
          can_apply: good,
        })
      : undefined,
  );
  const user = userEvent.setup();
  mount(<BudgetEditorPage budgetId={null} />);
  await user.click(await screen.findByRole("button", { name: "Fill from a CSV" }));
  const dialog = within(await screen.findByRole("dialog", { name: "Fill from a CSV" }));
  const file = new File(["Account number,Apr 2026"], "plan.csv", { type: "text/csv" });
  file.text = async () => "Account number,Apr 2026";
  const pick = () =>
    fireEvent.change(document.querySelector('input[type="file"]')!, { target: { files: [file] } });
  pick();
  expect(await dialog.findByText("1 account ready · 1 to fix")).toBeVisible();
  expect(dialog.getByRole("list", { name: "Rows to fix" })).toHaveTextContent(
    "Row 3, account 9999: No such account.",
  );
  expect(dialog.getByText("Columns not used: Notes")).toBeVisible();
  expect(dialog.getByRole("button", { name: "Fill the grid" })).toBeDisabled();
  good = true;
  pick();
  await waitFor(() => expect(dialog.getByRole("button", { name: "Fill the grid" })).toBeEnabled());
  await user.click(dialog.getByRole("button", { name: "Fill the grid" }));
  expect(await screen.findByLabelText("6000 Rent, May 2026")).toHaveValue("1100");
  expect(server.reads("reporting/preview_budget_import")[0]!.body).toMatchObject({
    fiscal_year_id: "fy-26",
    csv: "Account number,Apr 2026",
  });
});

it("only reads for someone who may not change budgets", async () => {
  world(undefined, false);
  mount(<BudgetEditorPage budgetId="b-1" />);
  expect(await screen.findByRole("region", { name: "Budget amounts" })).toBeVisible();
  await waitFor(() => expect(screen.queryByRole("textbox")).toBeNull());
  expect(screen.queryByRole("button", { name: "Activate" })).toBeNull();
});

it("puts a refused save in words", async () => {
  world((call) =>
    call.name === "reporting.budget.revise"
      ? receipt("DENIED", { error_code: "FORBIDDEN", error_reason: "budget_retired" })
      : undefined,
  );
  const user = userEvent.setup();
  mount(<BudgetEditorPage budgetId="b-1" />);
  const box = await screen.findByLabelText("6000 Rent, Apr 2026");
  await user.type(box, "5");
  await user.click(screen.getByRole("button", { name: "Save changes" }));
  expect(await screen.findByRole("alert")).toHaveTextContent(
    "This budget is retired and can’t change.",
  );
});

describe("the grid as text", () => {
  const row = (amounts: string[]): GridRow => ({
    account_id: "a",
    account_number: "1",
    account_name: "A",
    account_type: "EXPENSE",
    amounts,
  });
  it("shows no trailing zeros and sends exactly what was typed", () => {
    expect(["1500.0000", "0.0000", "-12.5000", "100"].map(typed)).toEqual([
      "1500",
      "",
      "-12.5",
      "100",
    ]);
    expect(toLines([row(["12,34,567.89", "", "-5"])])).toEqual([
      { account_id: "a", amounts: ["1234567.89", "0", "-5"] },
    ]);
    expect(toLines([row(["1.23456"])])).toBeNull();
    expect([badAmount("1e5"), badAmount("(5)"), badAmount("")]).toEqual([true, true, false]);
  });
  it("copies across from the first amount, not over what comes before it", () => {
    expect(carriedAcross(row(["", "7", "9"])).amounts).toEqual(["", "7", "7"]);
    expect(carriedAcross(row(["", ""])).amounts).toEqual(["", ""]);
  });
  it("finds the years in the periods", () => {
    expect(fiscalYears([...periods].reverse())).toMatchObject([
      { id: "fy-26", start: "2026-04-01", end: "2026-05-31" },
    ]);
  });
});
