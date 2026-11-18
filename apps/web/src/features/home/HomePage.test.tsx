import { cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, describe, expect, it } from "vitest";
import type { Overview } from "@finops/api-client";
import { workspaceKeys } from "../../lib/query";
import { suiteKeys } from "../suite/api";
import { displayMoney } from "../../lib/finance";
import { HomePage } from "./HomePage";

const clients: QueryClient[] = [];
afterEach(() => {
  cleanup();
  clients.splice(0).forEach((client) => client.clear());
});

function renderActivity(amount: string, netIncome = "0.0000"): void {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
  clients.push(client);
  const overview: Overview = {
    total_assets: "0.0000",
    receivables: "0.0000",
    receivable_count: 0,
    payables: "0.0000",
    payable_count: 0,
    net_income: netIncome,
    money_in: "0.0000",
    money_out: "0.0000",
    chart: [],
    activity: [
      {
        id: "synthetic-line",
        journal_entry_id: "synthetic-journal",
        posted_at: "2026-10-25T12:00:00+00:00",
        description: "Synthetic posted activity",
        account_name: "Synthetic account",
        debit_amount: amount,
        credit_amount: "0.0000",
      },
    ],
  };
  client.setQueryData(workspaceKeys.overview(), overview);
  client.setQueryData(workspaceKeys.suggestions(), []);
  client.setQueryData(workspaceKeys.approvals("REQUESTED"), { items: [], next_cursor: null });
  client.setQueryData(workspaceKeys.preferences(), { base_currency: "INR" });
  client.setQueryData(suiteKeys.members(), []);
  client.setQueryData(workspaceKeys.entityProfile(), { functional_currency: "INR" });
  render(
    <QueryClientProvider client={client}>
      <HomePage />
    </QueryClientProvider>,
  );
}

describe("exact recent activity rendering", () => {
  it.each([
    ["12500.0000", "12,500.0000"],
    ["-12500.1250", "-12,500.1250"],
    ["999999999999999999999999.9999", "999,999,999,999,999,999,999,999.9999"],
    ["0.0001", "0.0001"],
  ])("preserves %s through the real journal rollup and UI", async (wire, expected) => {
    renderActivity(wire);
    const amount = await screen.findByText(expected, { exact: true });
    expect(amount).toBeVisible();
    expect(amount.closest("button")).toHaveTextContent("Synthetic posted activity");
  });

  it("keeps raw wire validation strict instead of guessing currency or locale separators", () => {
    for (const invalidWire of ["12,500.0000", "₹12,500.0000", "12.500,0000", "USD 12500.0000"]) {
      expect(displayMoney(invalidWire)).toBe("—");
    }
  });

  it("keeps a large net income inspectable without nesting disclosure inside navigation", () => {
    const raw = "999999999999999.9999";
    renderActivity("0.0000", raw);
    expect(screen.getByRole("link", { name: "Net income" })).toHaveAttribute(
      "href",
      "/app/tools/reports",
    );
    const output = screen.getByLabelText("Unformatted exact amount");
    expect(output).toHaveTextContent(raw);
    expect(output.closest("button, a")).toBeNull();
    expect(screen.getByRole("button", { name: "View net income" })).toBeEnabled();
  });
});

describe("next decisions", () => {
  function renderDecisions(): void {
    const client = new QueryClient({ defaultOptions: { queries: { retry: false, gcTime: 0 } } });
    clients.push(client);
    const suggestion = (n: number) => ({
      id: `00000000-0000-4000-8000-00000000000${n}`,
      suggestion_type: "JOURNAL_ENTRY",
      payload: { description: `Entry ${n}` },
      proposed_amount: "10.0000",
      status: "PENDING",
      created_at: "2026-11-17T12:00:00+00:00",
    });
    client.setQueryData(workspaceKeys.suggestions(), [1, 2, 3, 4].map(suggestion));
    client.setQueryData(workspaceKeys.approvals("REQUESTED"), { items: [], next_cursor: null });
    client.setQueryData(workspaceKeys.preferences(), { base_currency: "CHF" });
    client.setQueryData(suiteKeys.members(), []);
    client.setQueryData(workspaceKeys.entityProfile(), { functional_currency: "CHF" });
    client.setQueryData(workspaceKeys.overview(), {
      total_assets: "0.0000",
      receivables: "0.0000",
      receivable_count: 0,
      payables: "0.0000",
      payable_count: 0,
      net_income: "0.0000",
      money_in: "0.0000",
      money_out: "0.0000",
      chart: [],
      activity: [],
    });
    render(
      <QueryClientProvider client={client}>
        <HomePage />
      </QueryClientProvider>,
    );
  }

  it("shows the first three decisions with their actions in the workspace currency", () => {
    renderDecisions();
    const section = screen.getByRole("region", { name: "Your next decisions" });
    expect(within(section).getAllByRole("button", { name: "Accept" })).toHaveLength(3);
    expect(within(section).getAllByText("CHF 10.0000")).toHaveLength(3);
    expect(within(section).queryByText("Entry 4")).not.toBeInTheDocument();
    expect(document.body.textContent).not.toContain("₹");
  });

  it("links See all to Tasks", async () => {
    renderDecisions();
    await userEvent.click(screen.getByRole("button", { name: /See all/ }));
    expect(window.location.pathname).toBe("/app/tasks");
  });
});
